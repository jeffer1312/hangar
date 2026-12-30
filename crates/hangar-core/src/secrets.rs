//! Tira credenciais do texto que vai ao modelo e do que volta dele. Só credencial: caminho, e-mail,
//! IP e hash de commit são fatos que a memória precisa (o limpador do relatório de problema os tira).
//! Limpar de novo não muda nada.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

static URL_USERINFO: LazyLock<Regex> = LazyLock::new(|| re(r#"(?i)\b([a-z][a-z0-9+.-]*://)[^\s/?#"'@:]+:[^\s/?#"']*@"#));
static AUTH_HEADER: LazyLock<Regex> = LazyLock::new(|| re(r#"(?i)(authorization):\s*(basic|bearer)\s+[^\s"'\\,;*]+"#));
static BEARER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bBearer[ \t]+[A-Za-z0-9._~+/=-]+"));
static JSON_SECRET: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)"(password|token|secret|api_key|apikey|access_token|refresh_token|client_secret|authorization)"\s*:\s*"[^"*][^"]*""#));
// O prefixo faz parte do nome (`DB_PASSWORD`, `PGPASSWORD`); `key=` sozinho pega `hotkey=ctrl` e afins.
static KEY_VALUE: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)\b([\w-]*(?:api_?key|passwd|password|secret|token))=([^&\s'"\\,;*][^&\s'"\\,;]*)"#));
static PREFIXED: LazyLock<Regex> = LazyLock::new(|| re(r"\b(sk-|glpat-|github_pat_|gh[pousr]_|xox[abpr]-|tskey-|hf_)[A-Za-z0-9_-]{8,}"));
static AWS: LazyLock<Regex> = LazyLock::new(|| re(r"\bAKIA[0-9A-Z]{16}\b"));
static JWT: LazyLock<Regex> = LazyLock::new(|| re(r"\beyJ[\w-]{8,}\.[\w-]+\.[\w-]*"));

pub fn scrub(text: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(text);
    out = apply(out, &URL_USERINFO, "${1}***@");
    out = apply(out, &AUTH_HEADER, "$1: $2 ***");
    out = apply(out, &BEARER, "Bearer ***");
    out = apply(out, &JSON_SECRET, r#""$1":"***""#);
    out = match KEY_VALUE.replace_all(&out, |found: &Captures| if literal(&found[2]) { format!("{}=***", &found[1]) } else { found[0].to_owned() }) {
        Cow::Owned(masked) => Cow::Owned(masked),
        Cow::Borrowed(_) => out,
    };
    out = apply(out, &PREFIXED, "$1***");
    out = apply(out, &AWS, "AKIA***");
    apply(out, &JWT, "eyJ***")
}

/// Referência de shell (`$(openssl …)`, `${SENHA}`, `$SENHA`) e booleano não guardam segredo: mascarar só estraga o comando.
pub fn literal(value: &str) -> bool {
    // `${SENHA:-valor}` e `$(CHAVE=valor cmd)` trazem o segredo dentro: só a referência pura escapa.
    let name = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let reference = value.strip_prefix('$').is_some_and(|rest| match (rest.strip_prefix('('), rest.strip_prefix('{')) {
        (Some(command), _) => !command.contains('='),
        (_, Some(braced)) => braced.strip_suffix('}').is_some_and(name),
        _ => name(rest) && !rest.contains(|c: char| c.is_ascii_lowercase()),
    });
    !reference && !matches!(value, "true" | "false")
}

fn apply<'a>(text: Cow<'a, str>, re: &Regex, rep: &str) -> Cow<'a, str> {
    match re.replace_all(&text, rep) {
        Cow::Owned(s) => Cow::Owned(s),
        Cow::Borrowed(_) => text,
    }
}

#[cfg(test)]
mod tests {
    use super::scrub;

    /// Montada em tempo de execução: a trava do repositório público recusa literal com cara de chave.
    fn fake(prefix: &str) -> String {
        format!("{prefix}{}", "abcdefghij".repeat(2))
    }

    #[test]
    fn credentials_go_facts_stay() {
        let text = format!(
            "chave {} e {}; Authorization: Bearer abc.def; password=hunter2 https://user:pw@host.com/x {{\"token\": \"t0k3n\"}}",
            fake("sk-ant-"),
            fake("ghp_")
        );
        let out = scrub(&text);
        for leaked in ["abcdefghij", "abc.def", "hunter2", "user:pw", "t0k3n"] {
            assert!(!out.contains(leaked), "{leaked} vazou: {out}");
        }
        let facts = "/home/ana/proj · 10.0.0.5 · a@b.com · 63f659545abcdef0123456789abcdef01234567 · hotkey=ctrl · FOO=1";
        assert_eq!(scrub(facts), facts);
    }

    #[test]
    fn a_prefixed_name_is_still_a_credential() {
        for name in ["DB_PASSWORD", "CP_AUTH_TOKEN", "PGPASSWORD", "accessToken", "OPENAI_API_KEY", "client-secret", "MYSQL_ROOT_PASSWD"] {
            assert_eq!(scrub(&format!("export {name}=hunter2 && run")), format!("export {name}=*** && run"));
        }
        assert_eq!(scrub("DB_PASSWORD=$ecreta"), "DB_PASSWORD=***", "senha que começa com cifrão ainda é senha");
        assert_eq!(scrub("password=${SENHA:-hunter2}"), "password=***", "o valor padrão é a senha");
        assert_eq!(scrub("TOKEN=$(API_KEY=hunter2 helper)"), "TOKEN=*** helper)");
        for fact in ["hotkey=ctrl", "keyboard=abnt2", "max_tokens=4096", "tokenizer=bpe", "secretaria=norte", "has_token=true",
            "CP_AUTH_TOKEN=$(openssl rand -hex 24) ./run", "DB_PASSWORD=$DB_PASSWORD", "DB_PASSWORD=${SENHA}"] {
            assert_eq!(scrub(fact), fact);
        }
    }

    #[test]
    fn scrubbing_twice_changes_nothing() {
        let once = scrub(&format!("{} password=x CP_AUTH_TOKEN=y Bearer zzz {{\"secret\": \"s\"}}", fake("sk-ant-"))).into_owned();
        assert_eq!(scrub(&once), once);
    }
}
