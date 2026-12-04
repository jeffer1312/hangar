//! Registro e consumo da intenção de reinício, com identidade de processo e journal injetados.
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use hangar_api::status::ExitKind;
use hangar_boot::life::Previous;

pub const FILE: &str = "stop-intent.json";
/// A marca só explica uma saída que veio logo depois dela.
pub(crate) const VALID_FOR: Duration = Duration::from_secs(600);

/// A marca de intenção lida na subida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Intent {
    pub kind: ExitKind,
    pub cause: String,
    pub from: Option<String>,
    pub to: Option<String>,
    /// O servidor que ia ser substituído.
    pub pid: u32,
    /// Segundos desde a época.
    pub ts: u64,
}

/// A marca gravada antes de um reinício: a pasta do Hangar e o pid marcado.
#[must_use = "o reinício que falha precisa apagar a marca"]
pub struct Marked {
    running: Option<(PathBuf, u32)>,
    same_process: fn(u32, f64) -> bool,
}

impl Marked {
    /// Sem marca: reinício que não para nada (instalação na mão).
    pub fn none() -> Self {
        Marked {
            running: None,
            same_process: |_, _| false,
        }
    }

    pub fn settle<T, E>(self, restarted: &Result<T, E>) {
        if restarted.is_err() {
            self.restart_failed();
        }
    }

    /// Só apaga a marca com o servidor marcado ainda de pé: reinício recusado. Se ele já saiu (a unit
    /// parou o velho e a nova não subiu), a marca explica essa saída e fica; o prazo e o pid a limitam.
    /// "De pé" é o processo vivo com o mesmo nascimento: morto sem `end`, o arquivo ainda diz `running`.
    pub fn restart_failed(self) {
        let Some((hangar_dir, pid)) = self.running else {
            return;
        };
        if !matches!(hangar_boot::life::running_pid(&hangar_dir, self.same_process), Ok(Some(running)) if running == pid)
        {
            return;
        }
        if let Err(error) = std::fs::remove_file(hangar_dir.join(FILE))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(code = "stop_intent_not_removed", kind = ?error.kind(), "marca de intenção do reinício que falhou não apagada; ela vence em 10 min");
        }
    }
}

/// Por que o servidor vai reiniciar. Quem reinicia de fato grava a marca com ela antes de derrubar o
/// processo; quem não derruba nada (instalação na mão) não grava.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartIntent {
    pub kind: ExitKind,
    pub cause: &'static str,
    pub from: Option<String>,
    pub to: Option<String>,
    /// A versão cujos scripts de reinício derrubam o servidor de pé; sem ela, a do `current`.
    pub scripts: Option<PathBuf>,
}

impl RestartIntent {
    pub fn new(kind: ExitKind, cause: &'static str) -> Self {
        RestartIntent {
            kind,
            cause,
            from: None,
            to: None,
            scripts: None,
        }
    }

    pub fn with_scripts(mut self, root: Option<PathBuf>) -> Self {
        self.scripts = root;
        self
    }

    pub fn between(mut self, from: Option<&str>, to: Option<&str>) -> Self {
        self.from = from.map(str::to_owned);
        self.to = to.map(str::to_owned);
        self
    }

    /// O relógio e a identidade do processo vêm de quem compõe o reinício.
    pub fn mark(
        &self,
        hangar_dir: &Path,
        now: fn() -> u64,
        same_process: fn(u32, f64) -> bool,
    ) -> Marked {
        before_restart(
            hangar_dir,
            self.kind,
            self.cause,
            self.from.as_deref(),
            self.to.as_deref(),
            now,
            same_process,
        )
    }
}

fn kind_code(kind: ExitKind) -> &'static str {
    match kind {
        ExitKind::Crash => "crash",
        ExitKind::Update => "update",
        ExitKind::Requested => "requested",
    }
}

fn kind_of(code: &str) -> Option<ExitKind> {
    match code {
        "crash" => Some(ExitKind::Crash),
        "update" => Some(ExitKind::Update),
        "requested" => Some(ExitKind::Requested),
        _ => None,
    }
}

/// Grava a marca imediatamente antes de derrubar o servidor. O pid é o do servidor de pé segundo
/// `server-life.json`, não o deste processo: o executor da atualização roda à parte. Sem servidor
/// de pé ou sem gravar, o reinício segue e a saída vira a parada que ele mesmo gravar. Servidor que
/// já morreu sem `end` também não ganha marca: ela esconderia a queda dele.
fn before_restart(
    hangar_dir: &Path,
    kind: ExitKind,
    cause: &str,
    from: Option<&str>,
    to: Option<&str>,
    now: fn() -> u64,
    same_process: fn(u32, f64) -> bool,
) -> Marked {
    let pid = match hangar_boot::life::running_pid(hangar_dir, same_process) {
        Ok(Some(pid)) => pid,
        Ok(None) => {
            tracing::warn!(
                code = "stop_intent_without_server",
                cause,
                "nenhum servidor de pé em server-life.json; o reinício segue sem marca de intenção"
            );
            return Marked::none();
        }
        Err(error) => {
            tracing::warn!(code = "stop_intent_life_unreadable", kind = ?error.kind(), cause, "server-life.json ilegível; o reinício segue sem marca de intenção");
            return Marked::none();
        }
    };
    let mut intent = Map::new();
    intent.insert("tipo".into(), json!(kind_code(kind)));
    intent.insert("causa".into(), json!(cause));
    if let Some(from) = from.filter(|from| !from.is_empty()) {
        intent.insert("de".into(), json!(from));
    }
    if let Some(to) = to.filter(|to| !to.is_empty()) {
        intent.insert("para".into(), json!(to));
    }
    intent.insert("pid".into(), json!(pid));
    intent.insert("ts".into(), json!(now()));
    let written = std::fs::create_dir_all(hangar_dir).and_then(|()| {
        hangar_core::fs::atomic_write(
            &hangar_dir.join(FILE),
            Value::Object(intent).to_string().as_bytes(),
        )
    });
    match written {
        Ok(()) => Marked {
            running: Some((hangar_dir.to_path_buf(), pid)),
            same_process,
        },
        Err(error) => {
            tracing::warn!(code = "stop_intent_unwritable", kind = ?error.kind(), cause, "marca de intenção não gravada; o reinício segue sem ela");
            Marked::none()
        }
    }
}

/// Lê e apaga a marca: cada subida a usa uma vez, e uma que não vale para esta vida não valerá depois.
pub(crate) fn take(hangar_dir: &Path) -> Result<Option<Intent>, std::io::ErrorKind> {
    let path = hangar_dir.join(FILE);
    let raw = match std::fs::read(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.kind()),
    };
    if let Err(error) = std::fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.kind());
    }
    parse(&raw).map(Some).ok_or(std::io::ErrorKind::InvalidData)
}

fn parse(raw: &[u8]) -> Option<Intent> {
    let value: Value = serde_json::from_slice(raw).ok()?;
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(Intent {
        kind: kind_of(value.get("tipo")?.as_str()?)?,
        cause: text("causa")?,
        from: text("de"),
        to: text("para"),
        pid: u32::try_from(value.get("pid")?.as_u64()?).ok()?,
        ts: value.get("ts")?.as_u64()?,
    })
}

/// Como a vida anterior saiu: o C2 sem o `erro`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitRecord {
    pub kind: ExitKind,
    pub cause: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Quando ela saiu (RFC 3339 UTC). O `ts` da linha é o da subida seguinte, que pode vir dias depois.
    pub when: Option<String>,
}

impl ExitRecord {
    fn from_intent(intent: &Intent, when: Option<String>) -> Self {
        ExitRecord {
            kind: intent.kind,
            cause: Some(intent.cause.clone()),
            from: intent.from.clone(),
            to: intent.to.clone(),
            when,
        }
    }

    /// A linha do diário. Só campos texto: o gravador descarta lista e booleano.
    pub fn line(&self, erro: Option<&str>) -> Value {
        let mut line = Map::new();
        line.insert("evento".into(), json!("hangar_server.saida"));
        line.insert("nivel".into(), json!("aviso"));
        line.insert("tipo".into(), json!(kind_code(self.kind)));
        let fields = [
            ("causa", self.cause.as_deref()),
            ("de", self.from.as_deref()),
            ("para", self.to.as_deref()),
            ("quando", self.when.as_deref()),
            ("erro", erro),
        ];
        for (key, value) in fields {
            if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
                line.insert(key.into(), json!(value));
            }
        }
        Value::Object(line)
    }
}

/// A marca vale só para o pid da vida anterior e por `VALID_FOR`.
fn valid_for(intent: &Intent, pid: Option<u32>, now: u64) -> bool {
    pid == Some(intent.pid) && intent.ts.abs_diff(now) < VALID_FOR.as_secs()
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn utc_secs(secs: u64) -> Option<String> {
    DateTime::from_timestamp(i64::try_from(secs).ok()?, 0).map(stamp)
}

fn utc_text(text: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| stamp(at.with_timezone(&Utc)))
}

/// A marca vence a parada gravada, porque um reinício que o systemd teve de matar pelo prazo ainda é
/// o reinício pedido. Sem marca: parada gravada sem falha é pedida (causa = o sinal); o resto é
/// queda, com a causa do journal quando há. O instante é o da parada gravada; sem ela, o da marca;
/// sem as duas (queda), o começo da vida, o único que o `server-life.json` guarda dela.
pub(crate) fn classify(
    previous: &Previous,
    intent: Option<&Intent>,
    journal: Option<&str>,
    now: u64,
) -> ExitRecord {
    // O prazo mede a marca contra a saída, não contra a subida: o servidor pode voltar horas depois.
    let stopped_at = previous
        .stop
        .as_ref()
        .and_then(|stop| stop.at)
        .unwrap_or(now);
    let valid = intent.filter(|intent| valid_for(intent, previous.pid, stopped_at));
    let when = previous
        .stop
        .as_ref()
        .and_then(|stop| stop.at)
        .and_then(utc_secs)
        .or_else(|| valid.and_then(|intent| utc_secs(intent.ts)))
        .or_else(|| previous.started.as_deref().and_then(utc_text));
    if let Some(intent) = valid {
        return ExitRecord::from_intent(intent, when);
    }
    match &previous.stop {
        Some(stop) if !stop.failed => ExitRecord {
            kind: ExitKind::Requested,
            cause: stop.cause.clone(),
            from: None,
            to: None,
            when,
        },
        stop => ExitRecord {
            kind: ExitKind::Crash,
            cause: journal
                .map(journal_cause)
                .or_else(|| stop.as_ref().and_then(|stop| stop.cause.clone())),
            from: None,
            to: None,
            when,
        },
    }
}

/// O `Result` da unit como código: `oom-kill` é falta de memória; o resto, com `_` no lugar de `-`.
pub fn journal_cause(result: &str) -> String {
    match result {
        "oom-kill" => "out_of_memory".into(),
        other => other
            .chars()
            .take(40)
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect(),
    }
}

/// O resultado da última falha da unit desde `since` (ISO de quando a vida ficou pronta).
pub trait Journal {
    fn failed_result(&self, since: Option<&str>) -> Option<String>;
}

/// As linhas da subida sobre a vida anterior: o C2 e, com a marca ilegível, o aviso dela. Consome a
/// marca. `pid`: o da vida descrita no `server-life.json`, que confere a marca também sem `previous`.
/// `errors`: as últimas linhas de erro do log, lidas só na queda.
/// `update`: o estado do executor, lido só quando a marca não explica a saída.
pub fn previous_exit(
    hangar_dir: &Path,
    previous: Option<&Previous>,
    pid: Option<u32>,
    errors: impl FnOnce() -> String,
    journal: &dyn Journal,
    now: u64,
    update: impl FnOnce() -> Result<Option<UpdateRun>, &'static str>,
) -> Vec<Value> {
    let mut lines = Vec::new();
    let intent = match take(hangar_dir) {
        Ok(intent) => intent,
        Err(kind) => {
            lines.push(json!({"evento": "hangar_server.intencao_ilegivel", "nivel": "aviso", "codigo": "stop_intent_unreadable", "tipo": format!("{kind:?}")}));
            None
        }
    };
    let life_pid = previous.map_or(pid, |previous| previous.pid);
    let stopped_at = previous
        .and_then(|previous| previous.stop.as_ref())
        .and_then(|stop| stop.at)
        .unwrap_or(now);
    // Quem parou a vida anterior pode ser uma versão de antes da marca: o executor dela, no meio do
    // reinício para esta versão, explica a saída que a marca não explica.
    let intent = match intent.filter(|intent| valid_for(intent, life_pid, stopped_at)) {
        Some(intent) => Some(intent),
        None => match update() {
            Err(code) => {
                lines.push(json!({"evento": "hangar_server.update_state_unreadable", "nivel": "aviso", "codigo": code}));
                None
            }
            Ok(run) => run
                .filter(|run| explains(hangar_dir, run, previous))
                .and_then(|run| Some(run.intent(life_pid?))),
        },
    };
    let Some(previous) = previous else {
        // A vida anterior parou sem gravar a causa (versão de antes da marca, na primeira atualização
        // para esta): a marca dela ainda explica a saída.
        if let Some(intent) = intent.as_ref() {
            lines.push(ExitRecord::from_intent(intent, utc_secs(intent.ts)).line(None));
        }
        return lines;
    };
    let mut record = classify(previous, intent.as_ref(), None, now);
    if record.kind == ExitKind::Crash {
        record = classify(
            previous,
            intent.as_ref(),
            journal
                .failed_result(previous.started.as_deref())
                .as_deref(),
            now,
        );
    }
    let erro = (record.kind == ExitKind::Crash).then(errors);
    lines.push(record.line(erro.as_deref()));
    lines
}

/// Uma atualização no passo de reiniciar, indo para a versão que acaba de subir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRun {
    pub from: Option<String>,
    pub to: String,
    /// Quando o passo de reiniciar começou: a hora da saída que ele explica.
    pub at: u64,
}

impl UpdateRun {
    fn intent(&self, pid: u32) -> Intent {
        Intent {
            kind: ExitKind::Update,
            cause: "package".into(),
            from: self.from.clone(),
            to: Some(self.to.clone()),
            pid,
            ts: self.at,
        }
    }
}

/// Qual passo de reiniciar já explicou uma saída: cada um vale uma vez.
const UPDATE_SEEN: &str = "stop-intent-update.seen";

/// O estado explica só a vida que já estava de pé quando o passo começou, e uma vez: a versão nova
/// caindo em laço logo depois é queda, não a mesma atualização de novo.
fn explains(hangar_dir: &Path, run: &UpdateRun, previous: Option<&Previous>) -> bool {
    let started = previous
        .and_then(|previous| previous.started.as_deref())
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    if started
        .is_some_and(|started| started.timestamp() >= i64::try_from(run.at).unwrap_or(i64::MAX))
    {
        return false;
    }
    let seen = hangar_dir.join(UPDATE_SEEN);
    if std::fs::read_to_string(&seen).is_ok_and(|text| text.trim() == run.at.to_string()) {
        return false;
    }
    if let Err(error) = hangar_core::fs::atomic_write(&seen, run.at.to_string().as_bytes()) {
        tracing::warn!(code = "stop_intent_update_seen_unwritable", kind = ?error.kind(), "passo de reiniciar usado não gravado; uma queda logo depois pode repetir a atualização");
    }
    true
}

/// O `estado.json` do executor: rodando, no passo `reiniciar` começado há menos de `VALID_FOR` e com
/// `versao_para` = `version`. Todo executor grava esses campos, também o das versões de antes da marca
/// de intenção. O prazo descarta o estado que um executor morto deixou: uma queda depois não é ele.
/// Sem arquivo é `Ok(None)`; arquivo que existe e não se lê volta o código para o diário.
pub fn update_run(
    update_state: &Path,
    version: &str,
    now: u64,
) -> Result<Option<UpdateRun>, &'static str> {
    let raw = match std::fs::read(update_state.join("estado.json")) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("update_state_unreadable"),
    };
    let state: Value = serde_json::from_slice(&raw).map_err(|_| "update_state_invalid")?;
    let text = |key: &str| state.get(key).and_then(Value::as_str);
    let started = text("etapa_inicio")
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .and_then(|at| u64::try_from(at.timestamp()).ok());
    let restarting = text("fase") == Some("rodando")
        && text("etapa") == Some("reiniciar")
        && text("versao_para") == Some(version);
    Ok(started
        .filter(|started| restarting && started.abs_diff(now) < VALID_FOR.as_secs())
        .map(|at| UpdateRun {
            from: text("versao_de").map(str::to_owned),
            to: version.to_owned(),
            at,
        }))
}

#[cfg(test)]
mod tests;
