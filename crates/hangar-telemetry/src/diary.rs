//! Projeção fechada do diário: texto livre e linhas sem origem e período comprovados não entram.
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;
use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::{API_ROUTES, CLIENT_CODES, CONTEXT, Code, ERROR_CLASSES, FAMILIES, FEATURE_ROUTES, HEALTH, MCP_CAUSES, SERVER_CODES,
    SESSION_UPLOAD_FEATURE, TARGETS, closed};
use crate::state::Collection;
use crate::wire::{MAX_COUNT, MAX_RECORD_FIELDS, MAX_RECORD_TRAIL, MAX_RECORDS, MAX_TRAIL_STEPS, Record, Step};

/// Nomes fixos que os apps gravam (`registrarDiag`, `telemetry_batch`); nome novo sai `other` até entrar aqui.
const SCREEN_EVENTS: &[&str] = &[
    "acao", "activity.subagents_failed", "ai_consent.host_missing", "ai_consent.present_timeout", "ai_consent.save_failed",
    "anexos.cache_falhou", "anexos.entrega_falhou", "anexos.miniatura_falhou", "anexos.video_aspect_failed",
    "aparelho.atrasou", "api.sem_rede", "api.voltou", "app.abriu", "app.crash", "app.crash_report_failed", "app.memory", "app.memory_failed", "app.oculto", "app.pronto",
    "app.update_failed", "app.visivel", "atualizacao.pronto", "atualizacao.sw_timeout", "atualizacao.tique", "atualizacao.tique.erro",
    "atualizar.reabrir_falhou", "auto_report.read_failed", "busca.arquivo_conta", "chat.back_gesture", "chat.opened", "chat.replay_dropped", "chat.reset", "chat.sincronia_falhou",
    "chat.tail_failed", "chat.vazio_no_fim", "chat.work_detail_failed", "connect.aparelho_falhou", "connect.aparelho_recusado", "connect.apple_failed", "connect.conta_ilegivel",
    "connect.conta_nao_apagada", "connect.google_failed", "connect.identidade_falhou", "connect.install_id_invalid",
    "connect.install_id_no_random", "connect.install_id_unreadable", "connect.install_id_unsaved",
    "connect.leitura_falhou", "connect.rota_nao_gravada", "connect.screen_failed", "connect.settings_failed", "connect.vouch_failed",
    "cota.agy_falhou", "cotacao.falhou", "dictation.audio_unattached", "dictation.background_unavailable",
    "dictation.ceiling_stale", "dictation.organization_failed", "dictation.pieces_fallback", "dictation.recording_failed", "dictation.upload_failed",
    "dictation.wav_unavailable", "docs.refresh_failed", "esfriamento.estado_invalido", "esfriamento.reconexao_falhou",
    "esfriamento.sem_armazem", "gallery.meta_failed", "guests.legacy_unreadable", "heavy_commands.save_failed", "integrations.oauth_browser_opened",
    "integrations.oauth_pending_failed", "integrations.tools_refresh_failed", "js.erro", "js.fatal", "js.promessa", "leitura", "lista.returned", "lista.abrir",
    "lista.falhou", "lista.identificador_falhou", "lista.par_ligar_falhou", "lista.pares_falhou", "lista.reconectar",
    "lista.retentativa", "lista.voltou", "login.camera_request_failed", "login.concluido", "login.falhou", "login.iniciado", "login.restaurado",
    "login.validacao", "machines.request_failed", "machines.warning_unreadable", "main_machine.failed", "night.opened", "night.seen_failed", "orientation.lock_failed", "outside_apps.close_failed", "outside_apps.stray_read_failed", "push.register_failed", "rede.offline", "rede.voltou",
    "rota.descoberta_falhou", "rota.escolhida", "rota.falhou", "rota.ouvinte_falhou", "servidor.checagem_falhou",
    "servidor.parado", "servidor.voltou", "servidores.cofre_falhou", "sse.abrir", "sse.caiu", "sse.conectou",
    "sse.mudo", "sse.quadro_falhou", "sse.reconectando", "sse.retentativa", "sse.voltou", "status.evento_invalido",
    "status.leitura_falhou", "status.peer_failed", "sync.cofre_ilegivel", "sync.cofre_sem_blob", "sync.falhou", "sync.pedido", "tela.ver",
    "telemetry.doc_open_failed", "telemetry.read_failed", "tour.sync_failed", "update.arrived_absent", "update.arrived_failed",
    "update.arrived_seen_failed", "update_all.identity_failed", "update_all.notes_failed", "update_all.search_failed",
    "voice.cleanup_failed", "voice.stop_failed", "voz.peers_falhou", "work_review.asset_failed",
    "work_review.draft_failed", "work_review.reread_failed",
    "voz.me_falhou",
    "row_layout.bad_json", "row_layout.read_failed", "row_layout.save_failed", "row_layout.save_skipped", "row_layout.set_aside_failed",
    "page.exceptions",
];
/// Leituras que os apps repetem e que não são recurso de `FEATURE_ROUTES`: só a falha delas chega ao diário.
const CLIENT_READS: &[(&str, &str, &str)] = &[
    ("GET", "/api/sessions", "sessions.list"), ("GET", "/api/sessions/{name}/history", "session.history"),
    ("GET", "/api/sessions/{name}/events", "session.events"), ("GET", "/api/sessions/events", "sessions.events"),
    ("POST", "/api/sessions/{name}/input", "session.input"), ("POST", "/api/sessions", "session.create"),
    ("POST", "/api/sessions/{name}/upload", SESSION_UPLOAD_FEATURE), ("POST", "/api/transcribe", "transcribe"),
    ("GET", "/api/me", "me"), ("GET", "/api/status", "status"), ("GET", "/api/status/peer/{id}", "status.peer"),
    ("GET", "/api/update/arrived", "update.arrived"),
    ("GET", "/api/integrations/oauth/callback", "integrations.oauth_callback"),
];
const SCREENS: &[&str] = &["chat", "lista", "sessions", "settings", "machines", "servers", "login", "board", "canvas", "archive", "search", "status", "mobile", "desktop", "celular",
    "anexos", "conversa", "integrations", "servidores", "work_review"];
/// O mesmo passo que deu certo até este tempo depois da última falha conta como recuperação.
const RECOVERY: TimeDelta = TimeDelta::minutes(2);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayDetail {
    pub records: Vec<Record>,
    pub trail: Vec<Step>,
    pub dropped_records: u64,
    pub dropped_steps: u64,
}

impl DayDetail {
    pub(crate) fn is_empty(&self) -> bool { self.records.is_empty() && self.trail.is_empty() && self.dropped_records == 0 && self.dropped_steps == 0 }
}

/// Lê, projeta e agrupa o dia UTC de um binário (`build`) fora do laço de rede; a função é bloqueante.
pub type DetailSource = Arc<dyn Fn(&str, &str, &Collection, DateTime<Utc>) -> io::Result<DayDetail> + Send + Sync>;

/// Só carrega valores fechados e números, nunca a linha original.
pub struct Entry {
    at: DateTime<Utc>,
    event: &'static str,
    level: &'static str,
    screen: Option<&'static str>,
    action: Option<&'static str>,
    code: &'static str,
    stage: &'static str,
    description: &'static str,
    ms: Option<u64>,
    cause: Option<&'static str>,
    /// Família do nome que esta versão não conhece (o evento saiu `other`).
    family: Option<&'static str>,
    /// Máquina da falha de rede, quando o app diz: a aberta ou outra cadastrada.
    target: Option<&'static str>,
    ctx: BTreeMap<String, String>,
    /// Aparelho que mandou a linha de tela; só serve para medir a volta da suspensão e não sai.
    device: Option<String>,
    /// Falha que o servidor percebeu sozinho: não é passo do dono e fica fora da trilha.
    health: bool,
}

/// A marca só é escrita por produtores autenticados; `origem` legado não prova autoria. Só entram linhas
/// carimbadas pelo binário `build`: o lote leva a versão em que cada coisa aconteceu.
pub fn project(line: &Value, day: &str, build: &str, period: &Collection, now: DateTime<Utc>, tools: &[&'static str]) -> Option<Entry> {
    let text = |key: &str| line.get(key).and_then(Value::as_str).unwrap_or_default();
    if text("telemetry_collection") != period.id || text("telemetry_build") != build { return None; }
    let time_field = if line.get("telemetry_at").is_some() { "telemetry_at" } else { "ts" };
    let at = DateTime::parse_from_rfc3339(text(time_field)).ok()?.with_timezone(&Utc);
    if at < period.since || at > now || crate::aggregate::day_of(at) != day { return None; }
    let level = match text("nivel") { "erro" => "error", "aviso" => "warn", "ok" => "ok", _ => return None };
    let mut ctx = context(line);
    let mut cause = None;
    let mut device = None;
    let mut health = false;
    let (mut family, mut target) = (None, None);
    let (event, screen, action, stage, code, description) = match text("telemetry_origin") {
        "owner_screen" => {
            if matches!(text("evento"), "settings.snapshot" | "machines.request_failed" | "app.visible_time" | "dictation.client_timing") { return None; }
            let event = Code::known(text("evento"), SCREEN_EVENTS).as_str();
            if event == "other" {
                let raw = text("evento");
                family = Some(Code::known(raw.split_once('.').map_or(raw, |(prefix, _)| prefix), FAMILIES).as_str());
            }
            let screen = ["tela", "vista"].iter().map(|key| text(key)).find(|value| !value.is_empty())
                .map(|value| Code::known(value, SCREENS).as_str());
            let stage = screen_stage(family.unwrap_or(event));
            // O pedido do app à API: a rota genérica do `detalhe` vira o código do recurso, e o código do servidor, a causa.
            // O `sse.caiu` manda só a rota (o canal é sempre GET); a `lista.falhou` sem rota é a lista.
            let request = match event {
                "acao" | "leitura" => Some(client_request(text("detalhe"))),
                "api.sem_rede" => Some(client_request(text("detalhe"))).filter(|(action, _)| *action != "other"),
                "sse.caiu" => Some(client_request(&format!("GET {}", text("detalhe")))).filter(|(action, _)| *action != "other"),
                "lista.falhou" => Some(match client_request(text("detalhe")) { ("other", _) => ("sessions.list", None), found => found }),
                _ => None,
            };
            if let Some((_, reason)) = request { cause = reason; }
            if cause.is_none() && !text("classe").is_empty() { cause = Some(Code::known(text("classe"), ERROR_CLASSES).as_str()); }
            if !text("alvo").is_empty() { target = Some(Code::known(text("alvo"), TARGETS).as_str()); }
            let description = match event {
                "api.sem_rede" | "rota.falhou" => "O aplicativo não conseguiu conectar ao servidor.",
                "sse.caiu" => "O fluxo de eventos do servidor foi interrompido.",
                "chat.sincronia_falhou" => "O aplicativo não conseguiu sincronizar a conversa com o servidor.",
                "chat.work_detail_failed" => "O aplicativo não conseguiu carregar as ferramentas de um trecho da conversa.",
                "app.crash" | "js.fatal" => "O aplicativo foi interrompido por um erro de execução.",
                "lista.falhou" => "O aplicativo não conseguiu carregar a lista de sessões.",
                "login.falhou" => "O aplicativo não conseguiu concluir a autenticação.",
                "dictation.recording_failed" => "O aplicativo não conseguiu gravar o áudio do ditado.",
                "dictation.upload_failed" => "O aplicativo não conseguiu enviar o áudio do ditado.",
                "acao" => "Um pedido do aplicativo ao servidor não deu certo.",
                "leitura" => "O aplicativo não conseguiu ler um dado do servidor.",
                _ => "",
            };
            let runtime = text("runtime");
            for (key, value) in [("client", text("cliente")), ("client_version", text("versao")),
                ("runtime", runtime.strip_prefix("native-").unwrap_or(runtime)), ("panic_at", text("panic_at")), ("exit", text("exit"))] {
                if let Some(value) = closed(CONTEXT, key, value).filter(|_| !value.is_empty()) { ctx.insert(key.into(), value); }
            }
            // Só as chaves `frame_N` da tabela `CONTEXT` saem: ela é o teto de quadros.
            for (i, frame) in text("frames").split_whitespace().enumerate() {
                let key = format!("frame_{i}");
                if let Some(value) = closed(CONTEXT, &key, frame) { ctx.insert(key, value); }
            }
            device = Some(text("cli")).filter(|cli| !cli.is_empty()).map(str::to_owned);
            (event, screen, request.map(|(action, _)| action), stage, client_code(text("codigo")), description)
        }
        "owner_http" if text("evento") == "http.action" => {
            let action = FEATURE_ROUTES.iter().find(|(_, _, name)| *name == text("action")).map_or("other", |(_, _, name)| *name);
            let (code, description) = server_failure(text("codigo"));
            ("http.action", None, Some(action), "request", code, description)
        }
        "owner_mcp" if text("evento") == "mcp.tool" => {
            let stage = match text("etapa") { "arguments" => "arguments", "cancelled" => "cancelled", _ => "dispatch" };
            let (code, description) = server_failure(text("codigo"));
            if code == "tool_failed" { cause = Some(Code::known(text("causa"), MCP_CAUSES).as_str()); }
            ("mcp.tool", None, Some(Code::known(text("action"), tools).as_str()), stage, code, description)
        }
        "server_health" => {
            let known = HEALTH.iter().find(|h| h.code == text("codigo") && h.event == text("evento"))?;
            if level == "ok" { return None; }
            health = true;
            cause = Some(Code::known(text("causa"), known.causes).as_str());
            (known.event, None, None, "health", known.code, known.description)
        }
        _ => return None,
    };
    Some(Entry { at, event, level, screen, action, code, stage, description, ms: line["ms"].as_u64().map(|ms| ms.min(3_600_000)),
        cause, family, target, ctx, device, health })
}

/// A etapa de uma linha de tela pela família do nome; nunca o texto da linha.
fn screen_stage(event: &str) -> &'static str {
    match event {
        "acao" | "leitura" | "lista.falhou" | "chat.work_detail_failed" => "request",
        "app.crash" | "js.fatal" | "js.erro" | "js.promessa" => "runtime",
        "dictation.recording_failed" => "record",
        "dictation.upload_failed" => "upload",
        "chat.sincronia_falhou" => "stream",
        _ => match event.split_once('.').map_or(event, |(family, _)| family) {
            "login" => "authenticate",
            "rota" | "api" | "rede" | "servidor" | "servidores" | "esfriamento" | "connect" => "connect",
            "sse" => "stream",
            "lista" | "machines" | "status" | "cotacao" | "cota" | "busca" | "docs" | "gallery" => "request",
            "anexos" => "attachment",
            "dictation" | "voice" | "voz" => "voice",
            "sync" | "tour" | "guests" => "sync",
            "update" | "update_all" | "atualizacao" | "atualizar" => "update",
            _ => "other",
        },
    }
}

/// `detalhe` do pedido do app (`MÉTODO /rota/genérica — código`): o recurso da rota e o código do servidor, só das
/// listas. A rota genérica troca o segmento opaco por `*`; o modelo do axum o tem como `{x}`.
fn client_request(detail: &str) -> (&'static str, Option<&'static str>) {
    let (route, reason) = detail.split_once(" — ").unwrap_or((detail, ""));
    let Some((method, path)) = route.split_once(' ') else { return ("other", None) };
    let same = |template: &str| {
        let (mut a, mut b) = (template.split('/'), path.split('/'));
        loop {
            match (a.next(), b.next()) {
                (None, None) => return true,
                (Some(t), Some(p)) if t == p || (t.starts_with('{') && !p.is_empty()) => {}
                _ => return false,
            }
        }
    };
    let action = FEATURE_ROUTES.iter().chain(CLIENT_READS).find(|(m, template, _)| *m == method && same(template))
        .map(|(_, _, code)| *code)
        .or_else(|| API_ROUTES.iter().find(|(template, _)| same(template)).map(|(_, code)| *code))
        .unwrap_or("other");
    let reason = server_failure(reason).0;
    (action, (reason != "other").then_some(reason))
}

/// O retrato que o servidor gravou na linha (`ctx`), só com chaves e valores da tabela `CONTEXT`.
fn context(line: &Value) -> BTreeMap<String, String> {
    let Some(raw) = line.get("ctx").and_then(Value::as_object) else { return BTreeMap::new() };
    raw.iter().filter_map(|(key, value)| Some((key.clone(), closed(CONTEXT, key, value.as_str()?)?)))
        .take(MAX_RECORD_FIELDS).collect()
}

/// O código do app; o do servidor que ele repassa (`erro_*`, `server_starting`) também vale.
fn client_code(code: &str) -> &'static str {
    match code {
        "route_timeout" | "TimeoutError" | "timeouterror" => "route_timeout",
        "AbortError" | "aborterror" => "aborted", "TypeError" | "typeerror" => "type_error",
        "Error" | "error" => "js_error", "SyntaxError" | "syntaxerror" => "json_invalido",
        status if status.len() == 3 && status.bytes().all(|b| b.is_ascii_digit()) => {
            match Code::known(&format!("http_{status}"), CLIENT_CODES).as_str() {
                "other" => match status.as_bytes()[0] { b'2' => "http_2xx", b'3' => "http_3xx", b'4' => "http_4xx", b'5' => "http_5xx", _ => "other" },
                exact => exact,
            }
        }
        other => match Code::known(other, CLIENT_CODES).as_str() {
            "other" => other.strip_prefix("retry_").map_or_else(|| server_failure(other).0, client_code),
            known => known,
        },
    }
}

/// Códigos diagnósticos do servidor com significado estável no pacote.
pub fn known_failure(code: &str) -> bool { server_failure(code).0 != "other" }

fn server_failure(code: &str) -> (&'static str, &'static str) {
    match code {
        "erro_sessao_inexistente" => ("erro_sessao_inexistente", "A sessão pedida não existe mais."),
        "locate_timeout" => ("locate_timeout", "A descoberta da sessão não respondeu a tempo."),
        "runtime_unhealthy" => ("runtime_unhealthy", "O processo responsável pela sessão não aceita comandos."),
        "erro_corpo_invalido" => ("erro_corpo_invalido", "O pedido não corresponde ao formato esperado."),
        "erro_interacao_desatualizada" => ("erro_interacao_desatualizada", "A interação indicada já mudou na sessão."),
        "http_400" => ("http_400", "O servidor rejeitou o formato ou os parâmetros do pedido."),
        "http_403" => ("http_403", "A operação não foi autorizada pelo servidor."),
        "http_404" => ("http_404", "O servidor não encontrou o recurso pedido."),
        "http_409" => ("http_409", "O estado atual do recurso impediu a operação."),
        "http_422" => ("http_422", "O servidor não aceitou os valores do pedido."),
        "http_429" => ("http_429", "O servidor limitou novas tentativas."),
        "http_500" => ("http_500", "O servidor encontrou uma falha interna ao executar o pedido."),
        "http_502" => ("http_502", "O serviço necessário retornou uma resposta inválida ou indisponível."),
        "http_503" => ("http_503", "O serviço necessário não estava disponível."),
        "http_504" => ("http_504", "O serviço necessário não respondeu a tempo."),
        "invalid_arguments" => ("invalid_arguments", "Os argumentos da ferramenta não correspondem ao formato esperado."),
        "unknown_tool" => ("unknown_tool", "O servidor MCP não reconheceu a ferramenta solicitada."),
        "tool_failed" => ("tool_failed", "A ferramenta informou que não concluiu a operação."),
        "tool_cancelled" => ("tool_cancelled", "A chamada da ferramenta foi cancelada antes de retornar."),
        other => (Code::known(other, SERVER_CODES).as_str(), ""),
    }
}

/// Agrupa só depois da projeção. Cada falha traz os passos antes da primeira e da última vez, o retrato
/// das duas e o que aconteceu depois da última.
pub fn build(mut entries: Vec<Entry>) -> DayDetail {
    entries.sort_by_key(|entry| entry.at);
    let mut detail = DayDetail::default();
    let mut signatures = HashMap::<_, usize>::new();
    // O texto do passo só é montado quando uma falha o copia.
    let mut recent = VecDeque::<(&str, Option<&str>)>::with_capacity(MAX_RECORD_TRAIL);
    let mut trail = VecDeque::<Step>::new();
    // Passos do dono na ordem, e de cada registro o índice em `steps` da última vez.
    let mut steps = Vec::<(DateTime<Utc>, &str, &str)>::new();
    let mut last_step = Vec::<Option<usize>>::new();
    let mut visible = HashMap::<String, DateTime<Utc>>::new();
    for entry in entries {
        let Entry { at, event, level, screen, action, code, stage, description, ms, cause, family, target, mut ctx, device, health } = entry;
        let time = at.format("%H:%M:%S").to_string();
        let step = action.unwrap_or(event);
        if let Some(device) = &device {
            match event {
                "app.visivel" => { visible.insert(device.clone(), at); }
                "app.oculto" => { visible.remove(device); }
                _ if level != "ok" => {
                    let since = visible.get(device).map(|seen| at - *seen);
                    let resumed = match since { Some(d) if d < TimeDelta::seconds(5) => "lt5s", Some(d) if d < TimeDelta::seconds(30) => "lt30s", _ => "no" };
                    ctx.insert("resumed".into(), resumed.into());
                }
                _ => {}
            }
        }
        if !health {
            match trail.back_mut() {
                Some(last) if last.event == step && last.level == level && last.screen.as_deref() == screen => {
                    last.count = (last.count + 1).min(MAX_COUNT);
                    last.capped |= last.count == MAX_COUNT;
                }
                _ => {
                    if trail.len() == MAX_TRAIL_STEPS { trail.pop_front(); detail.dropped_steps += 1; }
                    trail.push_back(Step { t: time.clone(), event: step.into(), level: level.into(), screen: screen.map(str::to_owned), count: 1, capped: false });
                }
            }
            steps.push((at, step, level));
        }
        if level != "ok" {
            let signature = (event, action, level, code, stage, cause, family, target);
            let before: Vec<String> = recent.iter()
                .map(|(step, screen)| screen.map_or_else(|| (*step).to_owned(), |screen| format!("{step}:{screen}"))).collect();
            let at_step = (!health).then(|| steps.len() - 1);
            match signatures.get(&signature) {
                Some(&index) => {
                    let record = &mut detail.records[index];
                    record.count = (record.count + 1).min(MAX_COUNT);
                    record.capped |= record.count == MAX_COUNT;
                    record.last = time;
                    record.ctx_last = ctx;
                    record.trail_last = before;
                    last_step[index] = at_step;
                }
                None if detail.records.len() < MAX_RECORDS => {
                    signatures.insert(signature, detail.records.len());
                    let mut fields = BTreeMap::from([("codigo".into(), code.into()), ("etapa".into(), stage.into())]);
                    if !description.is_empty() { fields.insert("detalhe".into(), description.into()); }
                    if let Some(action) = action { fields.insert("action".into(), action.into()); }
                    if let Some(cause) = cause { fields.insert("causa".into(), cause.into()); }
                    if let Some(ms) = ms { fields.insert("ms".into(), ms.to_string()); }
                    if let Some(screen) = screen { fields.insert("tela".into(), screen.into()); }
                    if let Some(family) = family { fields.insert("familia".into(), family.into()); }
                    if let Some(target) = target { fields.insert("alvo".into(), target.into()); }
                    detail.records.push(Record { level: level.into(), event: event.into(), count: 1, first: time.clone(), last: time,
                        fields, trail: before.clone(), trail_last: before, ctx_first: ctx.clone(), ctx_last: ctx, after: None, capped: false });
                    last_step.push(at_step);
                }
                None => detail.dropped_records += 1,
            }
        }
        if !health {
            if recent.len() == MAX_RECORD_TRAIL { recent.pop_front(); }
            recent.push_back((step, screen));
        }
    }
    for (record, last) in detail.records.iter_mut().zip(last_step) {
        let Some(last) = last else { continue };
        let (at, step, _) = steps[last];
        let later = &steps[last + 1..];
        record.after = Some(match later.iter().find(|(_, s, level)| *s == step && *level == "ok") {
            Some((when, _, _)) if *when - at <= RECOVERY => "recovered",
            _ if later.is_empty() => "none",
            _ => "other_action",
        }.into());
    }
    detail.trail = trail.into();
    detail
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn telemetry_keeps_attachment_conversation_integration_server_and_review_screens() {
        let now = "2026-11-29T12:00:00Z".parse().unwrap();
        let period = Collection { id: "current".into(), since: "2026-11-29T00:00:00Z".parse().unwrap(), sealed_through: None };
        for screen in ["anexos", "conversa", "integrations", "servidores", "work_review"] {
            let row = json!({"ts": now, "evento": "tela.ver", "nivel": "ok", "tela": screen,
                "telemetry_origin": "owner_screen", "telemetry_collection": "current", "telemetry_build": "b"});
            let entry = project(&row, "2026-11-29", "b", &period, now, &[]).unwrap();
            let detail = build(vec![entry]);
            assert_eq!(detail.trail[0].screen.as_deref(), Some(screen));
        }
    }

    /// O passo que falha de novo por outra causa e depois dá certo em até 2 minutos recuperou.
    #[test]
    fn telemetry_recovery_looks_past_a_failure_of_the_same_step_with_another_cause() {
        let start: DateTime<Utc> = "2026-11-27T03:00:00Z".parse().unwrap();
        let entry = |secs: i64, level, cause| Entry { at: start + TimeDelta::seconds(secs), event: "mcp.tool", level, screen: None,
            action: Some("browser"), code: if level == "ok" { "other" } else { "tool_failed" }, stage: "dispatch", description: "", ms: None,
            cause, family: None, target: None, ctx: BTreeMap::new(), device: None, health: false };
        let detail = build(vec![entry(0, "error", Some("desktop_app_closed")), entry(30, "error", Some("cdp_closed")), entry(60, "ok", None)]);
        assert_eq!(detail.records[0].after.as_deref(), Some("recovered"));
        let late = build(vec![entry(0, "error", Some("desktop_app_closed")), entry(30, "error", Some("cdp_closed")), entry(200, "ok", None)]);
        assert_eq!(late.records[0].after.as_deref(), Some("other_action"), "sucesso depois de 2 minutos não é recuperação");
    }

    /// O retrato só tem chaves de `CONTEXT` e as `sessions.<agente>.<superfície>`: todas juntas cabem no teto do registro.
    #[test]
    fn telemetry_every_context_key_fits_the_record_limit() {
        use crate::events::{Provider, Surface};
        assert!(CONTEXT.len() + Provider::ALL.len() * Surface::ALL.len() <= MAX_RECORD_FIELDS);
    }

    #[test]
    fn telemetry_keeps_only_the_recent_trail_and_the_ten_steps_before_a_failure() {
        let at = "2026-11-27T03:00:00Z".parse().unwrap();
        let entry = |event, level| Entry { at, event, level, screen: None, action: None, code: "other",
            stage: "other", description: "", ms: None, cause: None, family: None, target: None, ctx: BTreeMap::new(), device: None, health: false };
        let mut entries: Vec<_> = (0..5002).map(|i| entry(if i % 2 == 0 { "app.visivel" } else { "app.oculto" }, "ok")).collect();
        entries.push(entry("sse.caiu", "error"));
        let detail = build(entries);
        assert_eq!((detail.trail.len(), detail.dropped_steps), (5000, 3));
        assert_eq!(detail.trail.last().unwrap().event, "sse.caiu");
        assert_eq!(detail.records[0].trail.len(), 10);
        assert_eq!(detail.records[0].trail.last().unwrap(), "app.oculto");
    }

    #[test]
    fn telemetry_mcp_and_http_project_only_catalogued_codes_not_raw_results() {
        let now = "2026-11-27T01:00:00Z".parse().unwrap();
        let period = Collection { id: "current".into(), since: "2026-11-27T00:00:00Z".parse().unwrap(), sealed_through: None };
        let row = |origin, event, action, code| json!({"ts": now, "telemetry_origin": origin, "telemetry_collection": "current",
            "nivel": "erro", "evento": event, "action": action, "codigo": code, "etapa": "dispatch", "ms": 73,
            "telemetry_build": "0.42.0-dev", "req": "private_fixture", "arguments": ["private_fixture"], "stdout": "private_fixture", "url": "private_fixture"});
        let rows = [row("owner_mcp", "mcp.tool", "send", "tool_failed"), row("owner_http", "http.action", "session.browser", "http_503")];
        let detail = build(rows.iter().filter_map(|row| project(row, "2026-11-27", "0.42.0-dev", &period, now, &["send"])).collect());
        assert_eq!((detail.records[0].fields["action"].as_str(), detail.records[0].fields["codigo"].as_str()), ("send", "tool_failed"));
        assert_eq!((detail.records[1].fields["etapa"].as_str(), detail.records[1].fields["ms"].as_str()), ("request", "73"));
        assert_eq!(detail.records[1].fields["detalhe"], "O serviço necessário não estava disponível.");
        assert!(!serde_json::to_string(&detail).unwrap().contains("private_fixture"));
    }

    #[test]
    fn telemetry_projection_uses_full_utc_time_and_never_groups_by_private_values() {
        let since = "2026-11-27T00:00:00.050Z".parse().unwrap();
        let period = Collection { id: "current".into(), since, sealed_through: None };
        let now = "2026-11-27T01:00:00Z".parse().unwrap();
        let row = |ts, collection, source, secret| json!({"telemetry_at": ts, "telemetry_origin": source, "telemetry_collection": collection,
            "nivel": "erro", "evento": "unknown_event", "tela": secret, "codigo": secret, "etapa": secret, "telemetry_build": "b",
            "detalhe": secret, "sessao": secret, "pilha": secret, "saida": secret});
        let rows = [
            row("2026-11-26T21:00:00.051-03:00", "current", "owner_screen", "private_value_a"),
            row("2026-11-27T00:00:01.100Z", "current", "owner_screen", "private_value_b"),
            row("2026-11-26T21:00:00.049-03:00", "current", "owner_screen", "before"),
            row("2026-11-27T00:00:00.100Z", "old", "owner_screen", "previous_period"),
            row("2026-11-27T00:00:00.100Z", "current", "tela", "unknown_origin"),
            row("2026-11-27T23:30:00-03:00", "current", "owner_screen", "other_utc_day"),
        ];
        let detail = build(rows.iter().filter_map(|row| project(row, "2026-11-27", "b", &period, now, &[])).collect());
        assert_eq!(detail.records.len(), 1);
        assert_eq!((detail.records[0].event.as_str(), detail.records[0].count, detail.records[0].last.as_str()), ("other", 2, "00:00:01"));
        assert_eq!(detail.trail[0].screen.as_deref(), Some("other"));
        let body = serde_json::to_string(&detail).unwrap();
        assert!(!body.contains("private_value"));
    }

    fn period() -> Collection { Collection { id: "current".into(), since: "2026-11-27T00:00:00Z".parse().unwrap(), sealed_through: None } }

    fn line(at: &str, origin: &str, event: &str, level: &str, extra: Value) -> Value {
        let mut row = json!({"ts": at, "telemetry_at": at, "telemetry_origin": origin, "telemetry_collection": "current",
            "telemetry_build": "0.42.0-abc1234", "evento": event, "nivel": level});
        row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        row
    }

    fn detail_of(rows: &[Value]) -> DayDetail {
        let now = "2026-11-27T23:00:00Z".parse().unwrap();
        build(rows.iter().filter_map(|row| project(row, "2026-11-27", "0.42.0-abc1234", &period(), now, &["browser"])).collect())
    }

    /// Os 227 avisos `other` da triagem eram estas linhas: o pedido do app, com a rota e o status.
    #[test]
    fn telemetry_client_requests_say_the_route_and_the_server_code_never_the_detail() {
        let screen = |at: &str, event: &str, level: &str, extra: Value| line(at, "owner_screen", event, level, extra);
        let rows = [
            screen("2026-11-27T10:00:00Z", "acao", "aviso", json!({"cliente": "android", "codigo": "409",
                "detalhe": "POST /api/sessions/*/answer — erro_interacao_desatualizada", "ms": 95})),
            screen("2026-11-27T10:00:01Z", "leitura", "aviso", json!({"cliente": "ios", "codigo": "404",
                "detalhe": "GET /api/sessions/*/history — codigo_privado_qualquer"})),
            screen("2026-11-27T10:00:02Z", "acao", "ok", json!({"codigo": "200", "detalhe": "POST /api/sessions/*/tasks/t-9f/stop"})),
            screen("2026-11-27T10:00:03Z", "acao", "erro", json!({"codigo": "500", "detalhe": "POST /api/rota/que/nao/existe"})),
            screen("2026-11-27T10:00:04Z", "sse.mudo", "aviso", json!({"codigo": "silencio", "tela": "lista"})),
        ];
        let detail = detail_of(&rows);
        let answer = &detail.records[0];
        assert_eq!((answer.event.as_str(), answer.fields["action"].as_str(), answer.fields["etapa"].as_str(), answer.fields["codigo"].as_str()),
            ("acao", "session.answer", "request", "http_409"));
        assert_eq!(answer.fields["causa"], "erro_interacao_desatualizada");
        let history = &detail.records[1];
        assert_eq!((history.fields["action"].as_str(), history.fields.get("causa")), ("session.history", None), "código fora da lista não sai");
        assert_eq!(detail.records[2].fields["action"], "other");
        assert_eq!((detail.records[3].event.as_str(), detail.records[3].fields["etapa"].as_str()), ("sse.mudo", "stream"));
        assert_eq!(detail.trail.iter().map(|s| s.event.as_str()).collect::<Vec<_>>(), ["session.answer", "session.history", "session.task_stop", "other", "sse.mudo"]);
        let body = serde_json::to_string(&detail).unwrap();
        assert!(!body.contains("codigo_privado") && !body.contains("t-9f") && !body.contains("/api/"), "{body}");
    }

    /// O que a triagem achava `other`: o status exato, a rota da falha de rede, o nome novo, a classe, o alvo e a versão.
    #[test]
    fn telemetry_screen_failures_keep_status_route_family_class_target_and_version() {
        let screen = |at: &str, event: &str, level: &str, extra: Value| line(at, "owner_screen", event, level, extra);
        let rows = [
            screen("2026-11-27T10:00:00Z", "api.sem_rede", "erro", json!({"codigo": "timeout", "detalhe": "POST /api/sessions/*/permission-modes"})),
            screen("2026-11-27T10:00:01Z", "sse.caiu", "aviso", json!({"codigo": "200", "detalhe": "/api/sessions/*/events"})),
            screen("2026-11-27T10:00:02Z", "lista.falhou", "erro", json!({"codigo": "conexao", "detalhe": "conexao: TypeError"})),
            screen("2026-11-27T10:00:03Z", "leitura", "aviso", json!({"codigo": "403", "detalhe": "GET /api/peers/identificador — erro_permissao_leitura"})),
            screen("2026-11-27T10:00:04Z", "tour.nome_que_esta_versao_nao_conhece", "aviso", json!({"codigo": "tour_progress_get_failed", "classe": "tls"})),
            screen("2026-11-27T10:00:05Z", "servidor.parado", "aviso", json!({"codigo": "server_parked", "alvo": "peer", "cliente": "ios",
                "versao": "1.9.0", "runtime": "native-6"})),
            screen("2026-11-27T10:00:06Z", "update.arrived_failed", "aviso", json!({"codigo": "update_arrived_failed", "classe": "texto livre",
                "alvo": "maquina-x"})),
        ];
        let detail = detail_of(&rows);
        let field = |i: usize, key: &str| detail.records[i].fields.get(key).map(String::as_str);
        assert_eq!((field(0, "action"), field(0, "codigo"), field(0, "etapa")), (Some("sessions.permission_modes"), Some("timeout"), Some("connect")));
        assert_eq!((field(1, "action"), field(1, "codigo")), (Some("session.events"), Some("http_2xx")), "o canal vem sem método: é GET");
        assert_eq!((field(2, "action"), field(2, "codigo")), (Some("sessions.list"), Some("conexao")));
        assert_eq!((field(3, "action"), field(3, "codigo"), field(3, "causa")), (Some("peers.identificador"), Some("http_403"), Some("erro_permissao_leitura")));
        assert_eq!((detail.records[4].event.as_str(), field(4, "familia"), field(4, "etapa"), field(4, "causa")),
            ("other", Some("tour"), Some("sync"), Some("tls")));
        assert_eq!((field(5, "codigo"), field(5, "alvo")), (Some("server_parked"), Some("peer")));
        let ctx = &detail.records[5].ctx_first;
        assert_eq!((ctx["client_version"].as_str(), ctx["runtime"].as_str()), ("1.9.0", "6"));
        assert_eq!((field(6, "causa"), field(6, "alvo")), (Some("other"), Some("other")), "classe e alvo fora da lista saem `other`");
        let body = serde_json::to_string(&detail).unwrap();
        assert!(!body.contains("texto livre") && !body.contains("maquina-x") && !body.contains("/api/"), "{body}");
    }

    #[test]
    fn telemetry_native_crash_says_where_it_panicked() {
        let crash = |site: &str| detail_of(&[line("2026-11-27T10:00:00Z", "owner_screen", "app.crash", "erro",
            json!({"cliente": "native", "codigo": "panic", "panic_at": site}))]).records[0].ctx_first["panic_at"].clone();
        assert_eq!(crash("desktop-native.src.interaction:171"), "desktop-native.src.interaction:171");
        assert_eq!(crash("C:/Users/u/x.rs:1"), "other", "caminho fora do código do Hangar não sai");
    }

    #[test]
    fn telemetry_ios_native_crash_says_the_signal() {
        let crash = |exit: &str| detail_of(&[line("2026-11-27T10:00:00Z", "owner_screen", "app.crash", "erro",
            json!({"cliente": "ios", "codigo": "native_crash", "exit": exit, "runtime": "native-8"}))]);
        let detail = crash("sigabrt");
        let record = &detail.records[0];
        assert_eq!((record.event.as_str(), record.fields.get("codigo").map(String::as_str)), ("app.crash", Some("native_crash")));
        assert_eq!((record.ctx_first["exit"].as_str(), record.ctx_first["runtime"].as_str()), ("sigabrt", "8"));
        assert_eq!(crash("Namespace SIGNAL, Code 6").records[0].ctx_first["exit"], "other", "texto do sistema não sai");
    }

    #[test]
    fn telemetry_crash_report_failure_keeps_its_reason() {
        for code in ["ack_mismatch", "record_invalid"] {
            let detail = detail_of(&[line("2026-11-27T10:00:00Z", "owner_screen", "app.crash_report_failed", "aviso",
                json!({"cliente": "ios", "codigo": code}))]);
            let record = &detail.records[0];
            assert_eq!((record.event.as_str(), record.fields.get("codigo").map(String::as_str)), ("app.crash_report_failed", Some(code)));
        }
    }

    #[test]
    fn telemetry_dictation_retry_keeps_the_status_of_the_refusal() {
        for (code, sent) in [("retry_400", "http_400"), ("retry_418", "http_4xx"), ("retry_failed", "retry_failed"), ("pending_audio_missing", "pending_audio_missing")] {
            assert_eq!(client_code(code), sent);
        }
    }

    #[test]
    fn telemetry_ios_native_crash_carries_the_app_frames() {
        let frames: Vec<String> = ["React+0x2158a8", "Hangar+0x584c", "/Users/eu/x+0x1", "React+0xzz"].into_iter()
            .map(str::to_owned).chain((0..10).map(|i| format!("React+0x{i:x}"))).collect();
        let detail = detail_of(&[line("2026-11-27T10:00:00Z", "owner_screen", "app.crash", "erro",
            json!({"cliente": "ios", "codigo": "native_crash", "exit": "sigabrt", "frames": frames.join(" ")}))]);
        let ctx = &detail.records[0].ctx_first;
        assert_eq!((ctx["frame_0"].as_str(), ctx["frame_1"].as_str()), ("react:2158a8", "hangar:584c"));
        assert_eq!((ctx["frame_2"].as_str(), ctx["frame_3"].as_str()), ("other", "other"), "caminho e endereço inválido não saem");
        assert_eq!(ctx["frame_7"], "react:3");
        assert!(!ctx.contains_key("frame_8"), "até oito quadros");
    }

    #[test]
    fn telemetry_screen_event_families_and_catalog_fit_the_receiver() {
        for event in SCREEN_EVENTS {
            let family = event.split_once('.').map_or(*event, |(prefix, _)| prefix);
            assert!(FAMILIES.contains(&family), "família de {event} fora de FAMILIES");
        }
        let routes = API_ROUTES.iter().map(|(_, code)| *code).chain(CLIENT_READS.iter().map(|(_, _, code)| *code));
        for name in routes.chain(SERVER_CODES.iter().copied()).chain(ERROR_CLASSES.iter().copied()).chain(FAMILIES.iter().copied()) {
            assert!(crate::wire::is_name(name), "{name}");
        }
    }

    /// A recusa da bancada chega ao diário pela causa: código que `http.rs` devolve e a lista não tem viraria `other`.
    #[test]
    fn bench_refusal_codes_keep_their_cause() {
        let http = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../hangar-bench/src/http.rs");
        let text = std::fs::read_to_string(&http).unwrap();
        let codes: Vec<&str> = text.match_indices("\"bench_").filter_map(|(at, _)| {
            let rest = &text[at + 1..];
            let end = rest.find(|c: char| !(c.is_ascii_lowercase() || c == '_'))?;
            rest[end..].starts_with('"').then(|| &rest[..end])
        }).collect();
        assert!(codes.len() > 10, "a varredura não achou os códigos: {codes:?}");
        for code in codes {
            assert_eq!(server_failure(code).0, code, "{code} fora de SERVER_CODES");
        }
    }

    /// Os apps de hoje: nome de evento, código e rota que um deles manda e a lista não tem chegaria `other`.
    /// Literal que tem a cara de evento sem ser um vai em `NOT_EVENTS`.
    #[test]
    fn telemetry_lists_know_every_name_the_clients_send() {
        const NOT_EVENTS: &[&str] = &["lista.agrupar", "voice.motivo", "update.failed"];
        const DROPPED: &[&str] = &["settings.snapshot", "machines.request_failed", "app.visible_time", "dictation.client_timing"];
        const FILE_SUFFIXES: &[&str] = &["ts", "tsx", "rs", "json", "css", "db", "main", "md"];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        for dir in ["../../mobile/src", "../../packages/core/src", "../../desktop-native/src"] {
            let dir = root.join(dir);
            client_sources(&dir, &mut files).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
        }
        assert!(files.len() > 100, "a varredura não achou os clientes: {}", files.len());
        let mut missing = std::collections::BTreeSet::new();
        for (path, text) in &files {
            for (at, literal) in literals(text) {
                if text[..at].trim_end().ends_with("==") { continue; }
                let slot = slot_key(&text[..at]);
                let event_like = literal.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'.');
                let family = literal.split_once('.').filter(|(_, rest)| !rest.contains('.') && !FILE_SUFFIXES.contains(rest)).map(|(f, _)| f);
                let named_event = event_like && (slot == Some("evento") && (literal.contains('.') || FAMILIES.contains(&literal))
                    || family.is_some_and(|f| FAMILIES.contains(&f)));
                if named_event && !SCREEN_EVENTS.contains(&literal) && !DROPPED.contains(&literal) && !NOT_EVENTS.contains(&literal) {
                    missing.insert(format!("evento {literal} ({path})"));
                }
                if slot == Some("codigo") && literal.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && client_code(literal) == "other" {
                    missing.insert(format!("codigo {literal} ({path})"));
                }
                if let Some(route) = client_route(literal) && !known_route(&route) {
                    missing.insert(format!("rota {route} ({path})"));
                }
            }
        }
        assert!(missing.is_empty(), "faltam nas listas de events.rs/diary.rs:\n{}", missing.into_iter().collect::<Vec<_>>().join("\n"));
    }

    fn client_sources(dir: &std::path::Path, out: &mut Vec<(String, String)>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !matches!(name.as_str(), "tests" | "__tests__") { client_sources(&path, out)?; }
                continue;
            }
            let test = name.contains(".test.") || name.ends_with("tests.rs") || name.ends_with("_test.rs");
            if test || !(name.ends_with(".ts") || name.ends_with(".tsx") || name.ends_with(".rs")) { continue; }
            let mut text = std::fs::read_to_string(&path)?;
            if name.ends_with(".rs") && let Some(cut) = text.find("#[cfg(test)]") { text.truncate(cut); }
            out.push((path.display().to_string(), text));
        }
        Ok(())
    }

    /// Cada literal entre aspas da mesma linha, com a posição da aspa de abertura.
    fn literals(text: &str) -> Vec<(usize, &str)> {
        let mut found = Vec::new();
        let mut rest = text.char_indices().peekable();
        while let Some((start, quote)) = rest.next() {
            if !matches!(quote, '\'' | '"' | '`') { continue; }
            let mut end = None;
            for (i, c) in rest.by_ref() {
                if c == quote { end = Some(i); break; }
                if c == '\n' { break; }
            }
            if let Some(end) = end { found.push((start, &text[start + 1..end])); }
        }
        found
    }

    /// A chave do campo em que o literal está (`evento: …`, `"codigo": …`), pelo trecho desde a última vírgula ou chave.
    fn slot_key(before: &str) -> Option<&str> {
        let line = before.rsplit('\n').next().unwrap_or(before);
        let piece = line.rsplit([',', '{', '(']).next().unwrap_or(line).trim_start();
        let key = piece.split(':').next()?.trim().trim_matches('"');
        (piece.contains(':') && matches!(key, "evento" | "codigo")).then_some(key)
    }

    /// A rota no formato dos modelos (`{}` no segmento variável); interpolação no meio do segmento não é rota fixa.
    fn client_route(literal: &str) -> Option<String> {
        let path = literal.strip_prefix('/')?.split(['?', '#']).next()?;
        if !path.starts_with("api/") { return None; }
        let mut route = String::from("/");
        let mut chars = path.chars().peekable();
        while let Some(c) = chars.next() {
            if (c == '$' && chars.peek() == Some(&'{')) || c == '{' {
                if c == '$' { chars.next(); }
                for c in chars.by_ref() { if c == '}' { break; } }
                route.push_str("{}");
            } else { route.push(c); }
        }
        let route = route.trim_end_matches('/');
        let route = route.strip_suffix("{}").filter(|r| !r.ends_with('/')).unwrap_or(route);
        let exotic = route.contains(['*', '<', '>', '…', '%', ' ', '|', '`', '$']) || route.contains("{}{}") || route == "/api";
        (!exotic).then(|| route.to_owned())
    }

    fn known_route(route: &str) -> bool {
        let same = |template: &str| {
            let (a, b): (Vec<_>, Vec<_>) = (template.split('/').collect(), route.split('/').collect());
            a.len() == b.len() && a.iter().zip(&b).all(|(t, p)| t == p || (t.starts_with('{') && !p.is_empty()))
        };
        FEATURE_ROUTES.iter().chain(CLIENT_READS).any(|(_, template, _)| same(template)) || API_ROUTES.iter().any(|(template, _)| same(template))
    }

    #[test]
    fn telemetry_keeps_only_the_lines_of_its_own_binary() {
        let mine = line("2026-11-27T10:00:00Z", "owner_screen", "sse.caiu", "aviso", json!({}));
        let mut older = mine.clone();
        older["telemetry_build"] = json!("0.41.0-abc1234");
        let mut unstamped = mine.clone();
        unstamped.as_object_mut().unwrap().remove("telemetry_build");
        let detail = detail_of(&[mine, older, unstamped]);
        assert_eq!(detail.records[0].count, 1, "linha de outro binário ou sem carimbo fica no lote dela");
    }

    #[test]
    fn telemetry_health_failures_carry_cause_and_context_but_stay_out_of_the_owner_trail() {
        let rows = [
            line("2026-11-27T10:00:00Z", "owner_http", "http.action", "ok", json!({"action": "session.browser"})),
            line("2026-11-27T10:00:05Z", "server_health", "health.state", "aviso", json!({"codigo": "terminal_observacao_falhou",
                "causa": "capture_timeout", "ctx": {"mem_free": "lt5", "provider": "claude", "nome": "minha-sessao", "model": "Meu Motor"}})),
            line("2026-11-27T10:01:00Z", "server_health", "health.state", "aviso", json!({"codigo": "terminal_observacao_falhou",
                "causa": "texto livre", "ctx": {"mem_free": "lt20"}})),
            line("2026-11-27T10:02:00Z", "server_health", "health.state", "aviso", json!({"codigo": "inventado", "causa": "x"})),
        ];
        let detail = detail_of(&rows);
        assert_eq!(detail.trail.len(), 1, "saúde do servidor não é passo do dono");
        assert_eq!(detail.records.len(), 2, "causa fora da lista vira outro registro, código fora da lista fica fora");
        let first = &detail.records[0];
        assert_eq!((first.fields["codigo"].as_str(), first.fields["causa"].as_str()), ("terminal_observacao_falhou", "capture_timeout"));
        assert_eq!(first.ctx_first, BTreeMap::from([("mem_free".into(), "lt5".into()), ("model".into(), "other".into()), ("provider".into(), "claude".into())]));
        assert_eq!(first.trail, ["session.browser"]);
        assert_eq!(first.after, None);
        assert_eq!(detail.records[1].fields["causa"], "other");
        assert!(!serde_json::to_string(&detail).unwrap().contains("minha-sessao"));
    }

    #[test]
    fn telemetry_record_keeps_both_trails_both_contexts_and_what_came_after() {
        let fail = |at: &str, mem: &str| line(at, "owner_mcp", "mcp.tool", "erro", json!({"action": "browser", "codigo": "tool_failed",
            "causa": "desktop_app_closed", "ctx": {"mem_free": mem}}));
        let ok = |at: &str, action: &str| line(at, "owner_mcp", "mcp.tool", "ok", json!({"action": action}));
        let rows = [
            line("2026-11-27T09:59:00Z", "owner_screen", "tela.ver", "ok", json!({"tela": "chat"})),
            fail("2026-11-27T10:00:00Z", "ge40"),
            ok("2026-11-27T10:05:00Z", "send"),
            fail("2026-11-27T10:06:00Z", "lt5"),
            ok("2026-11-27T10:07:00Z", "browser"),
        ];
        let record = &detail_of(&rows).records[0];
        assert_eq!(record.count, 2);
        assert_eq!(record.fields["causa"], "desktop_app_closed");
        assert_eq!(record.trail, ["tela.ver:chat"]);
        assert_eq!(record.trail_last, ["tela.ver:chat", "browser", "other"]);
        assert_eq!((record.ctx_first["mem_free"].as_str(), record.ctx_last["mem_free"].as_str()), ("ge40", "lt5"));
        assert_eq!(record.after.as_deref(), Some("recovered"));

        let late = [fail("2026-11-27T10:00:00Z", "lt5"), ok("2026-11-27T10:03:00Z", "browser")];
        assert_eq!(detail_of(&late).records[0].after.as_deref(), Some("other_action"), "depois de 2 min não é recuperação");
        assert_eq!(detail_of(&late[..1]).records[0].after.as_deref(), Some("none"));
    }

    #[test]
    fn telemetry_screen_failures_say_which_app_version_and_whether_it_just_came_back() {
        let screen = |at: &str, event: &str, level: &str, extra: Value| line(at, "owner_screen", event, level, extra);
        let rows = [
            screen("2026-11-27T10:00:00Z", "app.visivel", "ok", json!({"cli": "aparelho-1"})),
            screen("2026-11-27T10:00:02Z", "api.sem_rede", "erro", json!({"cli": "aparelho-1", "cliente": "ios", "versao": "1.4.2", "codigo": "503"})),
            screen("2026-11-27T10:05:00Z", "sse.caiu", "aviso", json!({"cli": "aparelho-1", "cliente": "Meu App", "codigo": "silencio"})),
        ];
        let detail = detail_of(&rows);
        let net = &detail.records[0];
        assert_eq!(net.fields["codigo"], "http_503");
        assert_eq!((net.ctx_first["client"].as_str(), net.ctx_first["client_version"].as_str(), net.ctx_first["resumed"].as_str()), ("ios", "1.4.2", "lt5s"));
        let sse = &detail.records[1];
        assert_eq!((sse.fields["codigo"].as_str(), sse.ctx_first["client"].as_str(), sse.ctx_first["resumed"].as_str()), ("silencio", "other", "no"));
        assert!(!serde_json::to_string(&detail).unwrap().contains("aparelho-1"));
    }

    #[test]
    fn telemetry_projects_psmux_mismatch_browser_verb_and_windows_exit_causes_without_free_text() {
        let rows = [
            line("2026-11-27T10:00:00Z", "server_health", "health.psmux", "aviso", json!({
                "codigo": "psmux_direct_off", "causa": "psmux_direct_mismatch",
                "ctx": {"psmux_mismatch": "crlf", "raw": "sessao-secreta"}
            })),
            line("2026-11-27T10:01:00Z", "owner_mcp", "mcp.tool", "erro", json!({
                "action": "browser", "codigo": "tool_failed", "causa": "focus_not_editable",
                "ctx": {"browser_verb": "fill", "url": "https://segredo.interno/x"}
            })),
            line("2026-11-27T10:02:00Z", "owner_mcp", "mcp.tool", "erro", json!({
                "action": "browser_batch", "codigo": "tool_failed", "causa": "browser_verb_refused",
                "ctx": {"browser_verb": "click https://segredo.interno/token=123"}
            })),
            line("2026-11-27T10:03:00Z", "server_health", "health.server_exit", "erro", json!({
                "codigo": "server_exit", "causa": "os_reboot", "ctx": {"step": "restore"}
            })),
            line("2026-11-27T10:04:00Z", "server_health", "health.server_exit", "erro", json!({
                "codigo": "server_exit", "causa": "launcher_gone", "ctx": {"step": "restore"}
            })),
        ];
        let detail = detail_of(&rows);
        assert_eq!(detail.records.len(), 5, "{:?}", detail.records);
        assert_eq!(detail.records[0].ctx_first.get("psmux_mismatch").map(String::as_str), Some("crlf"));
        assert_eq!(detail.records[1].fields["causa"], "focus_not_editable");
        assert_eq!(detail.records[1].ctx_first.get("browser_verb").map(String::as_str), Some("fill"));
        assert_eq!(detail.records[2].ctx_first.get("browser_verb").map(String::as_str), Some("other"), "verbo fora da lista sai other");
        assert_eq!(detail.records[3].fields["causa"], "os_reboot");
        assert_eq!(detail.records[4].fields["causa"], "launcher_gone");
        let wire = serde_json::to_string(&detail).unwrap();
        assert!(!wire.contains("segredo.interno"));
        assert!(!wire.contains("sessao-secreta"));
    }
}
