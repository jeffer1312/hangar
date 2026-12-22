//! Uma rodada de sonho: analisadores em paralelo, um organizador, e a conferência antes de qualquer
//! máquina ser tocada. Quem grava a memória é quem chama, com o resultado conferido daqui.

pub mod review;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Mutex;

use futures_util::stream::{self, StreamExt};

use crate::budget::{analyzer_call_cap, organizer_call_cap, MAX_PARALLEL};
use crate::memory::INDEX;
use crate::state::Suggestion;

pub const ANALYZER_MODEL: &str = "claude-haiku-5-5";
/// O padrão de quem junta as notas; a configuração do Sonho pode trocá-lo.
pub const ORGANIZER_MODEL: &str = "sonnet";
/// Abaixo das 200 linhas que o Claude Code carrega: sobra folga para o que as sessões gravam entre
/// uma noite e outra.
pub const INDEX_MAX_LINES: usize = 160;
pub const INDEX_MAX_BYTES: usize = 25 * 1024;
pub const USER_MEMORY_FILE: &str = "memoria-do-usuario.md";
pub const USER_MEMORY_MAX_LINES: usize = 100;
/// Quanto o organizador pode deixar a pasta crescer além do que havia, salvo assunto novo.
pub const GROWTH: f64 = 1.3;
/// O índice tem uma linha por nota: com este alvo ele fica bem abaixo do que o Claude Code lê.
pub const NOTES_TARGET: usize = 90;
/// Quanto a pasta acima do alvo encolhe numa noite: juntar tudo de uma vez estoura o prazo do organizador.
pub const SHRINK: f64 = 0.85;
pub const NOTE_MAX_BYTES: usize = 6 * 1024;
/// Notas grandes que o organizador condensa por noite, das maiores para as menores.
pub const CONDENSE_PER_RUN: usize = 8;

const ANALYZER: &str = include_str!("prompts/analyzer.md");
const ORGANIZER: &str = include_str!("prompts/organizer.md");
const USER_MEMORY: &str = include_str!("prompts/user_memory.md");

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Auth {
    Key,
    Account(PathBuf),
}

pub struct Call<'a> {
    pub model: &'a str,
    /// `None` = o esforço padrão do modelo.
    pub effort: Option<&'a str>,
    pub prompt: String,
    pub workdir: &'a Path,
    pub budget_usd: f64,
    pub auth: Auth,
    /// Cada linha que o modelo solta enquanto trabalha (o `stream-json` do CLI).
    pub on_line: &'a (dyn Fn(&str) + Sync),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    Analyzer,
    Organizer,
    User,
}

impl CallKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Analyzer => "analyzer",
            Self::Organizer => "organizer",
            Self::User => "user",
        }
    }
}

/// Quem acompanha as chamadas: a tela mostra o andamento e o "Como sonhou" a partir daqui.
pub trait Observer: Sync {
    /// Devolve o número da chamada, que volta em `line` e `finished`.
    fn started(&self, kind: CallKind, label: &str, model: &str, prompt: &str) -> usize;
    fn line(&self, call: usize, line: &str);
    /// `error` é o texto do `DreamError`, que começa pelo código.
    fn finished(&self, call: usize, cost_usd: Option<f64>, error: Option<&str>);
}

pub struct Silent;

impl Observer for Silent {
    fn started(&self, _: CallKind, _: &str, _: &str, _: &str) -> usize {
        0
    }
    fn line(&self, _: usize, _: &str) {}
    fn finished(&self, _: usize, _: Option<f64>, _: Option<&str>) {}
}

pub struct Reply {
    pub cost_usd: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModelError {
    /// A chave respondeu "credit balance too low".
    NoCredit,
    /// A chamada bateu no teto que recebeu; o gasto até ali conta.
    Budget { cost_usd: f64 },
    /// Limite de uso da conta.
    Limited,
    /// A conta ou a chave ficou sem login ("Not logged in", token vencido, chave inválida).
    NotLoggedIn,
    /// A chamada passou do prazo e foi morta; conta como gasto o teto que ela tinha.
    Timeout { cost_usd: f64 },
    /// A pessoa mandou parar; `cost_usd` é o que se sabe do gasto até ali.
    Stopped { cost_usd: f64 },
    Other(String),
}

pub trait Model: Send + Sync {
    fn call<'a>(&'a self, call: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>>;
}

#[derive(Debug)]
pub enum DreamError {
    Model(ModelError),
    /// O resultado não passou na conferência: nenhuma memória foi tocada.
    Rejected(String),
    /// O teto já tinha acabado: a chamada nem começou, e por isso não aparece no "Como sonhou".
    Deferred,
    Io(io::Error),
}

impl fmt::Display for DreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(ModelError::NoCredit) => write!(f, "dream_no_credit"),
            Self::Model(ModelError::Budget { .. }) | Self::Deferred => write!(f, "dream_budget_exhausted"),
            Self::Model(ModelError::Limited) => write!(f, "dream_account_limited"),
            Self::Model(ModelError::NotLoggedIn) => write!(f, "dream_not_logged_in"),
            Self::Model(ModelError::Timeout { .. }) => write!(f, "dream_timeout"),
            Self::Model(ModelError::Stopped { .. }) => write!(f, "dream_stopped"),
            // O modelo que já deu um código (`dream_unparsed_output`) aparece com ele.
            Self::Model(ModelError::Other(e)) if e.starts_with("dream_") && e.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') => write!(f, "{e}"),
            Self::Model(ModelError::Other(e)) => write!(f, "dream_model_failed: {e}"),
            Self::Rejected(why) => write!(f, "dream_rejected: {why}"),
            Self::Io(e) => write!(f, "dream_io: {e}"),
        }
    }
}

impl From<io::Error> for DreamError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Arquivo de `inputs/`: uma parte de transcrição ou as notas de outra máquina.
pub struct Input {
    pub name: String,
    pub text: String,
    /// Notas de outra máquina: sem elas analisadas, gravar por cima apagaria o que só ela tem.
    /// Transcrição pode ficar para a próxima noite.
    pub required: bool,
}

/// Quem paga e quanto já foi gasto. A chave sem crédito passa para a conta, e a conta no limite
/// para a próxima com folga.
pub struct Payer<'a> {
    ledger: Mutex<Ledger>,
    /// A conta de mais folga fora as que já recusaram; `None` = nenhuma.
    fallback: &'a (dyn Fn(&[PathBuf]) -> Option<Auth> + Sync),
    observer: &'a dyn Observer,
    /// Modelo e esforço de quem junta as notas; o analisador tem o dele.
    organizer: (&'a str, Option<&'a str>),
}

struct Ledger {
    auth: Auth,
    key_usd: f64,
    account_usd: f64,
    /// Contas que responderam "limite" nesta rodada.
    refused: Vec<PathBuf>,
    key_refused: bool,
    /// Quem paga recusou e não sobrou outro: as chamadas seguintes param antes de subir o CLI.
    dead: Option<ModelError>,
}

impl Ledger {
    fn add(&mut self, auth: &Auth, cost: f64) {
        match auth {
            Auth::Key => self.key_usd += cost,
            Auth::Account(_) => self.account_usd += cost,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spent {
    pub key_usd: f64,
    pub account_usd: f64,
    pub auth: Auth,
    /// A chave respondeu "sem crédito" nesta rodada.
    pub key_refused: bool,
}

impl<'a> Payer<'a> {
    pub fn new(auth: Auth, fallback: &'a (dyn Fn(&[PathBuf]) -> Option<Auth> + Sync)) -> Self {
        let ledger = Ledger { auth, key_usd: 0.0, account_usd: 0.0, refused: Vec::new(), key_refused: false, dead: None };
        Self { ledger: Mutex::new(ledger), fallback, observer: &Silent, organizer: (ORGANIZER_MODEL, None) }
    }

    pub fn observed(self, observer: &'a dyn Observer) -> Self {
        Self { observer, ..self }
    }

    pub fn organizing(self, model: &'a str, effort: Option<&'a str>) -> Self {
        Self { organizer: (model, effort), ..self }
    }

    pub fn spent(&self) -> Spent {
        let l = self.ledger.lock().unwrap();
        Spent { key_usd: l.key_usd, account_usd: l.account_usd, auth: l.auth.clone(), key_refused: l.key_refused }
    }

    async fn call(
        &self,
        model: &dyn Model,
        kind: CallKind,
        label: &str,
        prompt: &str,
        workdir: &Path,
        budget: impl Fn(f64) -> f64,
    ) -> Result<Reply, DreamError> {
        let choice = match kind {
            CallKind::Analyzer => (ANALYZER_MODEL, None),
            CallKind::Organizer | CallKind::User => self.organizer,
        };
        {
            let l = self.ledger.lock().unwrap();
            if let Some(dead) = &l.dead {
                return Err(DreamError::Model(dead.clone()));
            }
            if budget(l.key_usd + l.account_usd) <= 0.0 {
                return Err(DreamError::Deferred);
            }
        }
        let id = self.observer.started(kind, label, choice.0, prompt);
        let on_line = |line: &str| self.observer.line(id, line);
        let result = self.call_paying(model, choice, prompt, workdir, budget, &on_line).await;
        let cost = match &result {
            Ok(reply) => Some(reply.cost_usd),
            Err(DreamError::Model(ModelError::Budget { cost_usd } | ModelError::Timeout { cost_usd } | ModelError::Stopped { cost_usd })) => Some(*cost_usd),
            Err(_) => None,
        };
        self.observer.finished(id, cost, result.as_ref().err().map(ToString::to_string).as_deref());
        result
    }

    async fn call_paying(
        &self,
        model: &dyn Model,
        (name, effort): (&str, Option<&str>),
        prompt: &str,
        workdir: &Path,
        budget: impl Fn(f64) -> f64,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<Reply, DreamError> {
        loop {
            let (auth, budget_usd) = {
                let l = self.ledger.lock().unwrap();
                (l.auth.clone(), budget(l.key_usd + l.account_usd))
            };
            if budget_usd <= 0.0 {
                return Err(DreamError::Model(ModelError::Budget { cost_usd: 0.0 }));
            }
            let call = Call { model: name, effort, prompt: prompt.to_string(), workdir, budget_usd, auth: auth.clone(), on_line };
            match model.call(call).await {
                Ok(reply) => {
                    self.ledger.lock().unwrap().add(&auth, reply.cost_usd);
                    return Ok(reply);
                }
                Err(e @ (ModelError::NoCredit | ModelError::Limited | ModelError::NotLoggedIn))
                    if matches!((&auth, &e), (Auth::Key, ModelError::NoCredit) | (Auth::Account(_), ModelError::Limited | ModelError::NotLoggedIn)) =>
                {
                    let mut l = self.ledger.lock().unwrap();
                    // Outra chamada pode já ter trocado; só a primeira pergunta pela próxima conta.
                    if l.auth == auth {
                        match &auth {
                            Auth::Key => l.key_refused = true,
                            Auth::Account(dir) => l.refused.push(dir.clone()),
                        }
                        match (self.fallback)(&l.refused) {
                            Some(next) => l.auth = next,
                            None => {
                                l.dead = Some(e.clone());
                                return Err(DreamError::Model(e));
                            }
                        }
                    } else if let Some(dead) = &l.dead {
                        return Err(DreamError::Model(dead.clone()));
                    }
                }
                Err(e) if matches!(e, ModelError::Budget { .. } | ModelError::Timeout { .. } | ModelError::Stopped { .. }) => {
                    let (ModelError::Budget { cost_usd } | ModelError::Timeout { cost_usd } | ModelError::Stopped { cost_usd }) = e else { unreachable!() };
                    self.ledger.lock().unwrap().add(&auth, cost_usd);
                    return Err(DreamError::Model(e));
                }
                Err(e) => return Err(DreamError::Model(e)),
            }
        }
    }
}

pub struct Job<'a> {
    /// Pasta vazia criada por quem chama; é apagada por ele depois.
    pub workdir: &'a Path,
    pub base: &'a BTreeMap<String, String>,
    pub inputs: &'a [Input],
    pub cap_usd: f64,
    pub scrub: &'a (dyn Fn(&str) -> String + Sync),
}

#[derive(Debug)]
pub struct Outcome {
    pub files: BTreeMap<String, String>,
    pub retired: usize,
    pub organizer_reply: String,
    /// Entradas que o teto deixou sem análise; as sessões delas voltam na próxima noite.
    pub deferred: BTreeSet<String>,
    /// Gasto dos analisadores e o tamanho do que eles chegaram a ler, para medir a taxa do projeto.
    pub analyzer_usd: f64,
    pub analyzed_chars: usize,
}

pub fn notes_cap(before: usize) -> usize {
    if before > NOTES_TARGET {
        ((before as f64 * SHRINK).floor() as usize).max(NOTES_TARGET)
    } else {
        ((before.max(5) as f64 * GROWTH).ceil() as usize).min(NOTES_TARGET)
    }
}

/// As maiores notas acima de `NOTE_MAX_BYTES`, como o organizador as recebe no pedido.
fn oversized(mem: &Path) -> io::Result<String> {
    let mut big = Vec::new();
    for entry in fs::read_dir(mem)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let size = entry.metadata()?.len() as usize;
        if name != INDEX && size > NOTE_MAX_BYTES {
            big.push((size, name));
        }
    }
    big.sort_by(|a, b| b.cmp(a));
    let list: Vec<String> = big.iter().take(CONDENSE_PER_RUN).map(|(size, name)| format!("{name} ({} KB)", size.div_ceil(1024))).collect();
    Ok(if list.is_empty() { "none".into() } else { list.join(", ") })
}

pub async fn dream_project(job: &Job<'_>, payer: &Payer<'_>, model: &dyn Model) -> Result<Outcome, DreamError> {
    let mem = job.workdir.join("memory");
    let inputs = job.workdir.join("inputs");
    fs::create_dir_all(&mem)?;
    fs::create_dir_all(&inputs)?;
    for (name, content) in job.base {
        // A base pode vir de outra máquina: nome que sairia da pasta recusa a rodada.
        if !crate::memory::valid_name(name) {
            return Err(DreamError::Rejected(format!("nome inválido na base: {name}")));
        }
        // Nota gravada à mão pode trazer credencial: nada sai para o modelo sem o limpador.
        fs::write(mem.join(name), (job.scrub)(content))?;
    }
    for input in job.inputs {
        if !valid_input_name(&input.name) {
            return Err(DreamError::Rejected(format!("nome inválido na entrada: {}", input.name)));
        }
        fs::write(inputs.join(&input.name), (job.scrub)(&input.text))?;
    }
    let (cap, inputs_total) = (job.cap_usd, job.inputs.len());
    // As obrigatórias primeiro: o teto acaba nas transcrições do fim, que podem esperar.
    let mut order: Vec<usize> = (0..job.inputs.len()).collect();
    order.sort_by_key(|&i| !job.inputs[i].required);
    // Montadas antes e em caixa: um `map` que devolve bloco async deixa o futuro sem `Send` provável
    // dentro do `tokio::spawn` do servidor.
    let calls: Vec<BoxFut<'_, (usize, Result<Reply, DreamError>)>> = order
        .into_iter()
        .map(|i| -> BoxFut<'_, (usize, Result<Reply, DreamError>)> {
            let input = &job.inputs[i];
            let prompt = ANALYZER.replace("{input}", &format!("inputs/{}", input.name));
            Box::pin(async move {
                let result = payer.call(model, CallKind::Analyzer, &input.name, &prompt, job.workdir, move |spent| analyzer_call_cap(cap, spent, inputs_total)).await;
                (i, result)
            })
        })
        .collect();
    let results: Vec<(usize, Result<Reply, DreamError>)> = stream::iter(calls).buffer_unordered(MAX_PARALLEL).collect().await;
    let (mut deferred, mut analyzed_chars, mut analyzed, mut failure) = (BTreeSet::new(), 0, 0, None);
    for (i, result) in results {
        let input = &job.inputs[i];
        if !matches!(result, Err(DreamError::Deferred)) {
            analyzed_chars += input.text.len();
        }
        match result {
            Ok(_) => analyzed += 1,
            // O teto acabou: a sessão fica para a próxima noite e o organizador junta o que foi lido.
            Err(DreamError::Deferred | DreamError::Model(ModelError::Budget { .. })) if !input.required => {
                deferred.insert(input.name.clone());
            }
            Err(e) => {
                failure.get_or_insert(e);
            }
        }
    }
    if let Some(err) = failure {
        return Err(err);
    }
    if analyzed == 0 && !job.inputs.is_empty() {
        return Err(DreamError::Model(ModelError::Budget { cost_usd: 0.0 }));
    }
    let analyzer_usd = {
        let spent = payer.spent();
        spent.key_usd + spent.account_usd
    };
    let before = job.base.keys().filter(|n| n.as_str() != INDEX).count();
    let prompt = ORGANIZER
        .replace("{notes_before}", &before.to_string())
        .replace("{notes_cap}", &notes_cap(before).to_string())
        .replace("{large_notes}", &oversized(&mem)?);
    let reply = payer.call(model, CallKind::Organizer, "organizer", &prompt, job.workdir, |spent| organizer_call_cap(cap, spent)).await?;
    let (files, retired) = collect(job.workdir, job.scrub)?;
    Ok(Outcome { files, retired, organizer_reply: reply.text, deferred, analyzer_usd, analyzed_chars })
}

/// Nome montado a partir de dados de outras máquinas: só `[A-Za-z0-9._-]`, sem começar por ponto.
pub fn valid_input_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Confere o que os agentes deixaram. Qualquer coisa fora do formato recusa a rodada inteira.
fn collect(workdir: &Path, scrub: &dyn Fn(&str) -> String) -> Result<(BTreeMap<String, String>, usize), DreamError> {
    if !fs::symlink_metadata(workdir.join("memory"))?.is_dir() {
        return Err(DreamError::Rejected("memory/ não é uma pasta".into()));
    }
    for entry in fs::read_dir(workdir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name != "memory" && name != "inputs" {
            return Err(DreamError::Rejected(format!("arquivo fora de memory/: {name}")));
        }
    }
    let mem = workdir.join("memory");
    let mut files = BTreeMap::new();
    let mut retired = 0;
    for entry in fs::read_dir(&mem)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_file() || !crate::memory::valid_name(&name) {
            return Err(DreamError::Rejected(format!("fora do formato em memory/: {name}")));
        }
        let content = fs::read_to_string(entry.path())?;
        let trimmed = content.trim();
        if trimmed.is_empty() || (trimmed.starts_with("MOVED TO") && !trimmed.contains('\n')) {
            retired += 1;
            continue;
        }
        // Credencial que escapou do prompt sai da nota; o resto da rodada vale.
        files.insert(name, scrub(&content));
    }
    let index = files.get(INDEX).ok_or_else(|| DreamError::Rejected("MEMORY.md ausente".into()))?;
    if index.lines().count() > INDEX_MAX_LINES || index.len() > INDEX_MAX_BYTES {
        return Err(DreamError::Rejected(format!("MEMORY.md com {} linhas e {} bytes", index.lines().count(), index.len())));
    }
    Ok((files, retired))
}

pub struct UserJob<'a> {
    pub workdir: &'a Path,
    /// `(projeto, conteúdo)` de cada nota `user`/`feedback`.
    pub notes: &'a [(String, String)],
    pub claude_md: &'a str,
    pub current: &'a str,
    pub cap_usd: f64,
    pub scrub: &'a (dyn Fn(&str) -> String + Sync),
}

#[derive(Debug, PartialEq)]
pub struct UserOutcome {
    pub content: String,
    pub suggestions: Vec<Suggestion>,
}

pub async fn dream_user(job: &UserJob<'_>, payer: &Payer<'_>, model: &dyn Model) -> Result<UserOutcome, DreamError> {
    let inputs = job.workdir.join("inputs");
    fs::create_dir_all(&inputs)?;
    for (n, (project, content)) in job.notes.iter().enumerate() {
        fs::write(inputs.join(format!("notes-{n}.md")), format!("PROJECT {project}\n\n{}", (job.scrub)(content)))?;
    }
    fs::write(inputs.join("CLAUDE.md"), (job.scrub)(job.claude_md))?;
    fs::write(job.workdir.join(USER_MEMORY_FILE), job.current)?;
    let cap = job.cap_usd;
    payer.call(model, CallKind::User, "user", USER_MEMORY, job.workdir, |spent| organizer_call_cap(cap, spent)).await?;
    let content = fs::read_to_string(job.workdir.join(USER_MEMORY_FILE))?;
    if content.lines().count() > USER_MEMORY_MAX_LINES {
        return Err(DreamError::Rejected(format!("{USER_MEMORY_FILE} com {} linhas", content.lines().count())));
    }
    let content = (job.scrub)(&content);
    let suggestions = match fs::read_to_string(job.workdir.join("suggestions.json")) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|e| DreamError::Rejected(format!("suggestions.json: {e}")))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    Ok(UserOutcome { content, suggestions })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Script = dyn Fn(&Call, usize) -> Result<Reply, ModelError> + Send + Sync;

    struct Fake {
        calls: AtomicUsize,
        script: Box<Script>,
    }

    impl Model for Fake {
        fn call<'a>(&'a self, call: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let out = (self.script)(&call, n);
            Box::pin(async move { out })
        }
    }

    fn fake(script: impl Fn(&Call, usize) -> Result<Reply, ModelError> + Send + Sync + 'static) -> Fake {
        Fake { calls: AtomicUsize::new(0), script: Box::new(script) }
    }

    fn ok(cost: f64) -> Result<Reply, ModelError> {
        Ok(Reply { cost_usd: cost, text: "{}".into() })
    }

    /// Analisador grava uma nota por entrada; organizador refaz o índice com o que existir.
    fn agents(call: &Call) {
        let mem = call.workdir.join("memory");
        if call.model == ANALYZER_MODEL {
            let input = call.prompt.split("inputs/").nth(1).unwrap().split('`').next().unwrap().replace(".txt", "");
            fs::write(mem.join(format!("{input}.md")), format!("---\nname: {input}\n---\nfato de {input}\n")).unwrap();
        } else {
            let mut names: Vec<String> = fs::read_dir(&mem)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n != INDEX)
                .collect();
            names.sort();
            let index: String = names.iter().map(|n| format!("- [{n}]({n}) — nota\n")).collect();
            fs::write(mem.join(INDEX), index).unwrap();
        }
    }

    fn redact(text: &str) -> String {
        text.replace("sk-ant-", "[chave]")
    }

    fn inputs() -> Vec<Input> {
        vec![Input { name: "s1.txt".into(), text: "USER:\na".into(), required: false }, Input { name: "s2.txt".into(), text: "USER:\nb".into(), required: false }]
    }

    fn base() -> BTreeMap<String, String> {
        BTreeMap::from([("MEMORY.md".to_string(), "- [velha](velha.md) — x\n".to_string()), ("velha.md".to_string(), "fato velho".to_string())])
    }

    #[tokio::test]
    async fn normal_round_adds_notes_and_sums_cost() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            agents(call);
            ok(0.1)
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        let out = dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(out.files.keys().collect::<Vec<_>>(), ["MEMORY.md", "s1.md", "s2.md", "velha.md"]);
        let spent = payer.spent();
        assert!((spent.key_usd - 0.3).abs() < 1e-9);
        assert_eq!(spent.account_usd, 0.0);
    }

    #[tokio::test]
    async fn no_credit_moves_the_rest_of_the_round_to_the_account_once() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            if call.auth == Auth::Key {
                return Err(ModelError::NoCredit);
            }
            agents(call);
            ok(0.1)
        });
        let asked = AtomicUsize::new(0);
        let fallback = |_: &[PathBuf]| {
            asked.fetch_add(1, Ordering::SeqCst);
            Some(Auth::Account("/conta".into()))
        };
        let payer = Payer::new(Auth::Key, &fallback);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        let spent = payer.spent();
        assert!(spent.key_refused);
        assert_eq!(spent.auth, Auth::Account("/conta".into()));
        assert!((spent.account_usd - 0.3).abs() < 1e-9);
    }

    #[tokio::test]
    async fn account_at_its_limit_moves_to_the_next_and_none_left_stops_the_queue() {
        let next = |refused: &[PathBuf]| ["/a", "/b"].iter().map(PathBuf::from).find(|d| !refused.contains(d)).map(Auth::Account);
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            if call.auth == Auth::Account("/a".into()) {
                return Err(ModelError::Limited);
            }
            agents(call);
            ok(0.1)
        });
        let payer = Payer::new(Auth::Account("/a".into()), &next);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(payer.spent().auth, Auth::Account("/b".into()));

        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|_, _| Err(ModelError::Limited));
        let payer = Payer::new(Auth::Account("/a".into()), &next);
        let inputs = vec![
            Input { name: "s0-p0.txt".into(), text: "USER:\na".into(), required: false },
            Input { name: "s1-p0.txt".into(), text: "USER:\nb".into(), required: false },
            Input { name: "s2-p0.txt".into(), text: "USER:\nc".into(), required: false },
        ];
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        assert!(matches!(dream_project(&job, &payer, &model).await, Err(DreamError::Model(ModelError::Limited))));
        // Uma tentativa em cada conta; as outras entradas nem sobem o CLI.
        assert_eq!(model.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn account_without_login_moves_to_the_next() {
        let next = |refused: &[PathBuf]| ["/a", "/b"].iter().map(PathBuf::from).find(|d| !refused.contains(d)).map(Auth::Account);
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            if call.auth == Auth::Account("/a".into()) {
                return Err(ModelError::NotLoggedIn);
            }
            agents(call);
            ok(0.1)
        });
        let payer = Payer::new(Auth::Account("/a".into()), &next);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(payer.spent().auth, Auth::Account("/b".into()));
        assert_eq!(DreamError::Model(ModelError::NotLoggedIn).to_string(), "dream_not_logged_in");
    }

    #[tokio::test]
    async fn no_credit_without_an_account_fails_the_round() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|_, _| Err(ModelError::NoCredit));
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        assert!(matches!(dream_project(&job, &payer, &model).await, Err(DreamError::Model(ModelError::NoCredit))));
    }

    #[test]
    fn the_folder_grows_up_to_the_target_and_shrinks_toward_it_a_step_a_night() {
        assert_eq!(notes_cap(3), 7);
        assert_eq!(notes_cap(41), 54);
        assert_eq!(notes_cap(80), NOTES_TARGET);
        assert_eq!(notes_cap(150), 127);
        assert_eq!(notes_cap(100), NOTES_TARGET);
    }

    #[test]
    fn the_organizer_gets_the_biggest_notes_first_and_never_the_index() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(INDEX), "x".repeat(20_000)).unwrap();
        fs::write(tmp.path().join("pequena.md"), "x".repeat(100)).unwrap();
        fs::write(tmp.path().join("media.md"), "x".repeat(7_000)).unwrap();
        fs::write(tmp.path().join("diario.md"), "x".repeat(46_000)).unwrap();
        assert_eq!(oversized(tmp.path()).unwrap(), "diario.md (45 KB), media.md (7 KB)");
        for n in 0..10 {
            fs::write(tmp.path().join(format!("n{n}.md")), "x".repeat(8_000)).unwrap();
        }
        assert_eq!(oversized(tmp.path()).unwrap().split(", ").count(), CONDENSE_PER_RUN);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(oversized(empty.path()).unwrap(), "none");
    }

    #[tokio::test]
    async fn exhausted_cap_defers_the_rest_and_the_organizer_keeps_what_was_read() {
        let tmp = tempfile::tempdir().unwrap();
        // A primeira análise esgota a parte dos analisadores: as outras nem começam.
        let model = fake(|call, _| {
            agents(call);
            ok(if call.model == ANALYZER_MODEL { 0.8 } else { 0.1 })
        });
        let none = |_: &[PathBuf]| None;
        let log = Log::default();
        let payer = Payer::new(Auth::Key, &none).observed(&log);
        let base = base();
        let inputs = vec![
            Input { name: "s0-p0.txt".into(), text: "USER:\na".into(), required: false },
            Input { name: "s1-p0.txt".into(), text: "USER:\nbb".into(), required: false },
            Input { name: "s2-p0.txt".into(), text: "USER:\nccc".into(), required: false },
        ];
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 1.0, scrub: &redact };
        let out = dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(out.deferred.len(), 2, "{:?}", out.deferred);
        let read: Vec<&Input> = inputs.iter().filter(|i| !out.deferred.contains(&i.name)).collect();
        assert_eq!(read.len(), 1);
        assert!(out.files.contains_key(&read[0].name.replace(".txt", ".md")));
        assert!((out.analyzer_usd - 0.8).abs() < 1e-9);
        assert_eq!(out.analyzed_chars, read[0].text.len());
        let log = log.0.lock().unwrap();
        assert_eq!(log.iter().filter(|l| l.starts_with("start Analyzer")).count(), 1, "{log:?}");
        assert!(log.iter().any(|l| l.starts_with("start Organizer")), "{log:?}");
    }

    #[tokio::test]
    async fn notes_of_another_machine_go_first_and_never_wait() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            agents(call);
            ok(if call.model == ANALYZER_MODEL { 0.8 } else { 0.1 })
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let base = base();
        let inputs = vec![
            Input { name: "s0-p0.txt".into(), text: "USER:\na".into(), required: false },
            Input { name: "memory-pc-1.txt".into(), text: "=== FILE x.md ===\nfato".into(), required: true },
        ];
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 1.0, scrub: &redact };
        let out = dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(out.deferred.into_iter().collect::<Vec<_>>(), ["s0-p0.txt"]);

        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            if call.prompt.contains("memory-pc-1.txt") {
                return Err(ModelError::Budget { cost_usd: 0.1 });
            }
            agents(call);
            ok(0.1)
        });
        let payer = Payer::new(Auth::Key, &none);
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        let err = dream_project(&job, &payer, &model).await.unwrap_err();
        assert_eq!(err.to_string(), "dream_budget_exhausted");
    }

    async fn rejected_by(organizer: impl Fn(&Path) + Send + Sync + 'static) -> String {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(move |call, _| {
            agents(call);
            if call.model == ORGANIZER_MODEL {
                organizer(call.workdir);
            }
            ok(0.1)
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        match dream_project(&job, &payer, &model).await {
            Err(DreamError::Rejected(why)) => why,
            other => panic!("esperava recusa, veio {other:?}"),
        }
    }

    #[tokio::test]
    async fn oversized_index_is_rejected() {
        let why = rejected_by(|w| fs::write(w.join("memory").join(INDEX), "- [x](x.md) — y\n".repeat(300)).unwrap()).await;
        assert!(why.contains("MEMORY.md"), "{why}");
    }

    #[tokio::test]
    async fn secret_in_a_note_is_redacted_and_the_round_stands() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            agents(call);
            if call.model == ORGANIZER_MODEL {
                fs::write(call.workdir.join("memory").join("deploy.md"), "token sk-ant-abc").unwrap();
            }
            ok(0.1)
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        let out = dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(out.files["deploy.md"], "token [chave]abc");
    }

    #[tokio::test]
    async fn secrets_in_the_base_and_inputs_never_reach_the_model() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            for dir in ["memory", "inputs"] {
                for entry in fs::read_dir(call.workdir.join(dir)).unwrap() {
                    let text = fs::read_to_string(entry.unwrap().path()).unwrap();
                    assert!(!text.contains("sk-ant-"), "{text}");
                }
            }
            agents(call);
            ok(0.1)
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let mut base = base();
        base.insert("deploy.md".into(), "token sk-ant-base".into());
        let inputs = vec![Input { name: "s1.txt".into(), text: "USER:\nsk-ant-conversa".into(), required: false }];
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        dream_project(&job, &payer, &model).await.unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            for entry in fs::read_dir(call.workdir.join("inputs")).unwrap() {
                let text = fs::read_to_string(entry.unwrap().path()).unwrap();
                assert!(!text.contains("sk-ant-"), "{text}");
            }
            fs::write(call.workdir.join(USER_MEMORY_FILE), "- x\n").unwrap();
            ok(0.1)
        });
        let payer = Payer::new(Auth::Key, &none);
        let notes = vec![("git:a/b/c".to_string(), "chave sk-ant-nota".to_string())];
        let job = UserJob { workdir: tmp.path(), notes: &notes, claude_md: "sk-ant-global", current: "", cap_usd: 5.0, scrub: &redact };
        dream_user(&job, &payer, &model).await.unwrap();
    }

    #[tokio::test]
    async fn file_outside_memory_or_in_a_subfolder_is_rejected() {
        let why = rejected_by(|w| fs::write(w.join("solto.md"), "x").unwrap()).await;
        assert!(why.contains("fora de memory/"), "{why}");
        let why = rejected_by(|w| fs::create_dir(w.join("memory").join("grupo")).unwrap()).await;
        assert!(why.contains("formato"), "{why}");
    }

    #[tokio::test]
    async fn retired_notes_are_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            agents(call);
            if call.model == ORGANIZER_MODEL {
                fs::write(call.workdir.join("memory").join("velha.md"), "MOVED TO [[s1]]\n").unwrap();
            }
            ok(0.1)
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let (base, inputs) = (base(), inputs());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        let out = dream_project(&job, &payer, &model).await.unwrap();
        assert!(!out.files.contains_key("velha.md"));
        assert_eq!(out.retired, 1);
    }

    #[derive(Default)]
    struct Log(Mutex<Vec<String>>);

    impl Observer for Log {
        fn started(&self, kind: CallKind, label: &str, model: &str, _prompt: &str) -> usize {
            let mut log = self.0.lock().unwrap();
            log.push(format!("start {kind:?} {label} {model}"));
            log.len()
        }
        fn line(&self, _call: usize, line: &str) {
            self.0.lock().unwrap().push(format!("line {line}"));
        }
        fn finished(&self, _call: usize, cost_usd: Option<f64>, error: Option<&str>) {
            self.0.lock().unwrap().push(format!("end {cost_usd:?} {error:?}"));
        }
    }

    #[tokio::test]
    async fn every_call_is_reported_with_its_lines_and_end() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            (call.on_line)("passo");
            if call.model == ANALYZER_MODEL && call.prompt.contains("s2.txt") {
                return Err(ModelError::Budget { cost_usd: 0.5 });
            }
            agents(call);
            ok(0.1)
        });
        let none = |_: &[PathBuf]| None;
        let log = Log::default();
        let payer = Payer::new(Auth::Key, &none).observed(&log);
        let inputs = vec![Input { name: "s1.txt".into(), text: "USER:\na".into(), required: false }];
        let base = base();
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        dream_project(&job, &payer, &model).await.unwrap();
        let log = log.0.lock().unwrap().clone();
        assert_eq!(
            log,
            [
                "start Analyzer s1.txt claude-haiku-5-5",
                "line passo",
                "end Some(0.1) None",
                "start Organizer organizer sonnet",
                "line passo",
                "end Some(0.1) None",
            ]
        );

        let tmp = tempfile::tempdir().unwrap();
        let failed = Log::default();
        let payer = Payer::new(Auth::Key, &none).observed(&failed);
        let inputs = vec![Input { name: "s2.txt".into(), text: "USER:\nb".into(), required: false }];
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        assert!(dream_project(&job, &payer, &model).await.is_err());
        assert_eq!(failed.0.lock().unwrap().last().unwrap(), "end Some(0.5) Some(\"dream_budget_exhausted\")");
    }

    #[tokio::test]
    async fn the_chosen_model_and_effort_reach_the_organizer_only() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            let expected = if call.prompt.contains("inputs/s") { (ANALYZER_MODEL, None) } else { ("claude-opus-5-6", Some("high")) };
            assert_eq!((call.model, call.effort), expected);
            agents(call);
            ok(0.1)
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none).organizing("claude-opus-5-6", Some("high"));
        let (inputs, base) = (inputs(), base());
        let job = Job { workdir: tmp.path(), base: &base, inputs: &inputs, cap_usd: 15.0, scrub: &redact };
        dream_project(&job, &payer, &model).await.unwrap();
        assert_eq!(model.calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn user_pass_keeps_the_file_short_and_returns_suggestions() {
        let tmp = tempfile::tempdir().unwrap();
        let model = fake(|call, _| {
            assert_eq!(call.model, ORGANIZER_MODEL);
            fs::write(call.workdir.join(USER_MEMORY_FILE), "## Comunicação\n- Responder em pt-BR.\n").unwrap();
            fs::write(call.workdir.join("suggestions.json"), r#"[{"text":"usar inglês","conflicts_with":"todo texto sai em pt-BR"}]"#).unwrap();
            ok(0.2)
        });
        let none = |_: &[PathBuf]| None;
        let payer = Payer::new(Auth::Key, &none);
        let notes = vec![("git:a/b/c".to_string(), "prefere pt-BR".to_string())];
        let job = UserJob { workdir: tmp.path(), notes: &notes, claude_md: "todo texto sai em pt-BR", current: "", cap_usd: 5.0, scrub: &redact };
        let out = dream_user(&job, &payer, &model).await.unwrap();
        assert!(out.content.contains("pt-BR"));
        assert_eq!(out.suggestions.len(), 1);
        assert!(tmp.path().join("inputs").join("notes-0.md").exists());
    }
}
