//! Erros do formato: cada um diz o arquivo e o campo, para quem monta a suíte corrigir sem adivinhar.
use std::path::PathBuf;

use crate::suite::Harness;

/// Arquivo da suíte, do caso ou dos competidores que não segue o formato.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: não deu para ler: {source}", .file.display())]
    Read { file: PathBuf, source: std::io::Error },
    /// TOML inválido, campo que falta, campo desconhecido ou de tipo errado.
    #[error("{}: {message}", .file.display())]
    Parse { file: PathBuf, message: String },
    #[error("{}: format precisa ser 1, veio {found}", .file.display())]
    Format { file: PathBuf, found: u32 },
    /// `sha^`, nome de branch ou SHA abreviado: a partida tem de ser um commit fixo.
    #[error("{}: {field} precisa ser o SHA completo (40 hex), veio {value:?}", .file.display())]
    NotSha { file: PathBuf, field: &'static str, value: String },
    #[error("{}: repo {repo:?} não está em [repos] do suite.toml (há: {known})", .file.display())]
    UnknownRepo { file: PathBuf, repo: String, known: String },
    #[error("{}: grade.command precisa de {{junit}}, o caminho do JUnit XML que a nota lê", .file.display())]
    MissingJunit { file: PathBuf },
    #[error("{}: grade.command tem {{junit}} entre aspas; o caminho já entra escapado, tire as aspas", .file.display())]
    QuotedJunit { file: PathBuf },
    #[error("{}: tests.new vazio; o caso precisa de ao menos um teste novo", .file.display())]
    EmptyNewTests { file: PathBuf },
    #[error("{}: sem arquivos; os testes escondidos são a nota do caso", .dir.display())]
    EmptyHidden { dir: PathBuf },
    /// O mesmo caminho nas duas pastas: não dá para saber qual versão o agente vê.
    #[error("{}: {} está em hidden/ e em helpers/", .case_dir.display(), .path.display())]
    HiddenInHelpers { case_dir: PathBuf, path: PathBuf },
    #[error("{}: contém {term:?}, proibido por forbidden_in_prompt do suite.toml", .file.display())]
    ForbiddenInPrompt { file: PathBuf, term: String },
    /// Id que vira nome de pasta e de sessão: só letras, dígitos, `.`, `_` e `-`.
    #[error("{}: {field} {value:?} só aceita letras, dígitos, '.', '_' e '-' (até 40)", .file.display())]
    BadId { file: PathBuf, field: &'static str, value: String },
    /// `__` separa caso, competidor e repetição no `exec_id`: `a__b` × `c` e `a` × `b__c` seriam a mesma pasta.
    #[error("{}: {field} {value:?} não pode ter \"__\", que separa caso e competidor no exec_id", .file.display())]
    DoubleUnderscoreId { file: PathBuf, field: &'static str, value: String },
    /// `--cases` e `--resume` acham o caso pela pasta `cases/<id>`; outro id ali seria outro caso.
    #[error("{}: id {id:?} precisa ser o nome da pasta do caso ({folder:?})", .file.display())]
    IdNotFolder { file: PathBuf, id: String, folder: String },
    /// O mesmo teste duas vezes (ou em `new` e `passing`) seria contado em dobro.
    #[error("{}: teste {id:?} repetido em [tests]", .file.display())]
    DuplicateTest { file: PathBuf, id: String },
    /// O curinga já conta as variantes: o id dele de novo em [tests] contaria duas vezes.
    #[error("{}: {id:?} já entra no curinga {wildcard:?} em [tests]", .file.display())]
    CoveredByWildcard { file: PathBuf, wildcard: String, id: String },
    #[error("{}: competidor {id:?} repetido", .file.display())]
    DuplicateCompetitor { file: PathBuf, id: String },
    /// O nome da sessão troca '.' por '-': os dois abririam a mesma sessão, e com `--parallel` um fecharia o outro.
    #[error("{}: competidores {first:?} e {second:?} dão o mesmo nome de sessão ('.' vira '-'); mude um dos ids", .file.display())]
    CompetitorSessionClash { file: PathBuf, first: String, second: String },
    #[error("{}: competidor {id:?}: harness {value:?} desconhecido (claude, codex ou antigravity)", .file.display())]
    UnknownHarness { file: PathBuf, id: String, value: String },
    #[error("{}: competidor {id:?}: engine só vale com harness = \"claude\", veio \"{harness}\"", .file.display())]
    EngineOutsideClaude { file: PathBuf, id: String, harness: Harness },
    #[error("{}: competidor {id:?}: service_tier diferente de default só vale com harness = \"codex\" ou Claude por engine, veio \"{harness}\"", .file.display())]
    TierOutsideCodex { file: PathBuf, id: String, harness: Harness },
}

/// Falha ao montar uma cópia, preparar o ambiente ou dar a nota. Na cópia do agente toda falha é
/// `setup_error`; na da nota, [`ExecError::status`] diz qual.
#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error("falta --repo {repo}=<clone>: o caso usa o repositório {repo:?}")]
    MissingRepo { repo: String },
    #[error("{}: {source}", .path.display())]
    Io { path: PathBuf, source: std::io::Error },
    /// Um `git` ou `tar` da montagem da cópia; `detail` traz a saída de erro dele.
    #[error("{step}: {detail}")]
    Copy { step: String, detail: String },
    #[error("setup {command:?} {outcome}; fim do log ({}):\n{tail}", .log.display())]
    Setup { command: String, outcome: String, log: PathBuf, tail: String },
    #[error("diff não aplica: {detail}")]
    DiffDoesNotApply { detail: String },
    #[error("comando de nota passou do prazo de {timeout_s} s; fim do log ({}):\n{tail}", .log.display())]
    GradeTimeout { timeout_s: u64, log: PathBuf, tail: String },
    /// JUnit ausente ou ilegível: o código de saída do comando não decide nada, só o arquivo.
    #[error("JUnit {}: {detail}; fim do log ({}):\n{tail}", .file.display(), .log.display())]
    Junit { file: PathBuf, detail: String, log: PathBuf, tail: String },
    #[error("{}: falta o solution.patch para validar o caso", .dir.display())]
    MissingSolution { dir: PathBuf },
    /// O `case.toml` escreve `[tests]` de um jeito que a regravação não preserva.
    #[error("{}: não sei regravar [tests] ({detail}); escreva as listas numa tabela [tests]", .file.display())]
    TestsTable { file: PathBuf, detail: String },
}

impl ExecError {
    /// Status do registro quando a falha acontece na cópia da nota.
    #[must_use]
    pub const fn status(&self) -> &'static str {
        match self {
            Self::Setup { .. } => "setup_error",
            _ => "grade_error",
        }
    }
}
