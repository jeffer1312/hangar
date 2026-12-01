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

/// A chave no topo do YAML, sem aspas nem comentário, ou a do JSON, que o kubectl também aceita.
fn parse(text: &str) -> Option<String> {
    let yaml = text.lines().find_map(|line| {
        let value = line.strip_prefix("current-context:")?.trim();
        let value = if value.starts_with('#') { "" } else { value };
        let quoted = ['"', '\''].into_iter().find_map(|quote| value.strip_prefix(quote)?.split(quote).next());
        Some(quoted.unwrap_or_else(|| value.split(" #").next().unwrap_or_default()).trim().to_owned())
    });
    yaml.or_else(|| {
        let at = text.find("\"current-context\"")? + "\"current-context\"".len();
        let value = text[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
        Some(value.split('"').next()?.trim().to_owned())
    })
}
