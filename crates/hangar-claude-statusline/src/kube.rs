//! O contexto do kubectl lido dos arquivos, sem `kubectl`: `KUBECONFIG` (ou `~/.kube/config`), e o
//! primeiro `current-context` não vazio vence, como na junção do kubectl.
use std::path::PathBuf;

use crate::context::Context;

/// ` ⎈ ctx` em ciano, ou ` ⚠ ctx` vermelho piscando quando o nome tem "prod".
pub(crate) fn segment(ctx: &Context) -> String {
    let Some(name) = current(ctx) else { return String::new() };
    if name.to_ascii_lowercase().contains("prod") {
        format!(" \x1b[5;1;97;41m⚠ {name}\x1b[0m")
    } else {
        format!(" \x1b[36m⎈ {name}\x1b[0m")
    }
}

fn current(ctx: &Context) -> Option<String> {
    files(ctx).iter().find_map(|file| parse(&std::fs::read_to_string(file).ok()?).filter(|name| !name.is_empty()))
}

fn files(ctx: &Context) -> Vec<PathBuf> {
    match ctx.var("KUBECONFIG") {
        Some(list) => std::env::split_paths(list).filter(|path| !path.as_os_str().is_empty()).collect(),
        None => ctx.home.iter().map(|home| home.join(".kube").join("config")).collect(),
    }
}

/// A chave no topo do YAML (ou do JSON, que o kubectl também aceita), com as aspas tiradas.
fn parse(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix("current-context:").or_else(|| line.trim_start().strip_prefix("\"current-context\":"))?;
        let value = rest.trim().trim_end_matches(',').trim_end();
        let unquoted = ['"', '\'']
            .into_iter()
            .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
            .unwrap_or(value);
        Some(unquoted.trim().to_owned())
    })
}
