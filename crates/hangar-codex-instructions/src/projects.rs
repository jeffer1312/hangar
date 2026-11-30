//! Descoberta dos escopos de instruções da conta e dos projetos.
use crate::Error;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// Aplica a distinção de caixa dos registros da plataforma indicada.
pub fn matches_json_record(path: &Path, windows: bool) -> bool {
    path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        if windows {
            static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            PATTERN
                .get_or_init(|| regex::Regex::new(r"(?i)\.json\z").expect("Padrão constante"))
                .is_match(&name)
        } else {
            name.ends_with(".json")
        }
    })
}
/// Lista os registros de autoria; uma pasta ausente equivale a uma lista vazia.
///
/// # Erros
/// Retorna `Error::Io` quando não é possível percorrer a pasta.
pub fn records(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut result = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if matches_json_record(&path, cfg!(windows)) {
            result.push(path);
        }
    }
    Ok(result)
}

/// Descobre os escopos até a raiz Git, usando a leitura de registros do hospedeiro.
/// Com `cwd`, ignora a configuração e os registros da conta.
///
/// # Erros
/// Propaga erros de leitura, TOML, caminho e da função `read_record`.
pub fn scopes(
    codex: &Path,
    cwd: Option<&Path>,
    mut read_record: impl FnMut(&Path) -> Result<Value, Error>,
) -> Result<BTreeSet<PathBuf>, Error> {
    let store = codex.join(".hangar-instrucoes");
    let mut projects = BTreeSet::new();
    if let Some(cwd) = cwd {
        projects.insert(cwd.to_owned());
    } else {
        let config = codex.join("config.toml");
        if config.exists() {
            let config = hangar_core::orq_codec::codec::ValueGuard(crate::toml::read(&config)?);
            if let Some(value) = config.get("projects") {
                match value {
                    Value::Object(table) => projects.extend(table.keys().map(PathBuf::from)),
                    Value::Array(items) => {
                        for item in items {
                            projects.insert(project_path(item)?);
                        }
                    }
                    Value::String(text) => {
                        projects.extend(text.chars().map(|ch| PathBuf::from(ch.to_string())))
                    }
                    _ => {
                        return Err(Error::Invalid(format!(
                            "'{}' object is not iterable",
                            type_name(value)
                        )));
                    }
                }
            }
        }
        for path in records(&store)? {
            let record = hangar_core::orq_codec::codec::ValueGuard(read_record(&path)?);
            if hangar_core::pycompat::truthy(&record["alvo"]) {
                let target = project_path(&record["alvo"])?;
                if let Some(parent) = target.parent().filter(|parent| *parent != codex) {
                    projects.insert(parent.to_owned());
                }
            }
        }
    }
    let mut scopes = BTreeSet::new();
    for project in projects
        .into_iter()
        .filter(|project| project.is_absolute() && project.is_dir())
    {
        let project = fs::canonicalize(project)?;
        let root = project
            .ancestors()
            .find(|path| path.join(".git").exists())
            .unwrap_or(&project);
        for path in project.ancestors() {
            scopes.insert(path.to_owned());
            if path == root {
                break;
            }
        }
    }
    Ok(scopes)
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn project_path(value: &Value) -> Result<PathBuf, Error> {
    value.as_str().map(PathBuf::from).ok_or_else(|| Error::Invalid(format!(
        "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'", type_name(value)
    )))
}
