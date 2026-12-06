//! `hangar-server history`: diagnóstico do que o servidor em execução devolve para uma conversa, o
//! `/history` e, com `--follow`, o SSE `/events` cru. Endereço e senha vêm de quem chama, e a senha nunca é impressa.
use std::io::Write;
use std::time::Duration;

const USAGE: &str = "hangar-server history <sessao> [--limit N] [--follow [segundos]] [--last-event-id ID [--header]]\n\
  sem --follow: imprime o JSON do GET /api/sessions/<sessao>/history (--limit N = os N últimos eventos)\n\
  --follow: imprime os quadros do SSE /api/sessions/<sessao>/events por N segundos (padrão 10)\n\
  --last-event-id: abre o SSE como retomada a partir desse id, na query (como o app ao reconectar)\n\
  --header: manda o id no cabeçalho Last-Event-ID, como a reconexão automática do EventSource";

struct Args {
    session: String,
    limit: Option<String>,
    follow: Option<u64>,
    last_event_id: Option<String>,
    header: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args { session: String::new(), limit: None, follow: None, last_event_id: None, header: false };
    let mut at = 0;
    while at < args.len() {
        match args[at].as_str() {
            "--limit" => { at += 1; parsed.limit = Some(args.get(at).ok_or("informe --limit N")?.clone()); }
            "--header" => parsed.header = true,
            "--last-event-id" => { at += 1; parsed.last_event_id = Some(args.get(at).ok_or("informe --last-event-id ID")?.clone()); }
            "--follow" => {
                let seconds = args.get(at + 1).and_then(|value| value.parse::<u64>().ok());
                if seconds.is_some() { at += 1; }
                parsed.follow = Some(seconds.unwrap_or(10));
                if parsed.follow == Some(0) { return Err("--follow pede ao menos 1 segundo".into()); }
            }
            flag if flag.starts_with("--") => return Err(format!("argumento desconhecido: {flag}")),
            name if parsed.session.is_empty() => parsed.session = name.to_owned(),
            extra => return Err(format!("argumento a mais: {extra}")),
        }
        at += 1;
    }
    if parsed.session.is_empty() { return Err("informe a sessão".into()); }
    if parsed.follow.is_some() && parsed.limit.is_some() { return Err("--limit só vale sem --follow".into()); }
    if parsed.follow.is_none() && (parsed.last_event_id.is_some() || parsed.header) { return Err("--last-event-id e --header só valem com --follow".into()); }
    if parsed.header && parsed.last_event_id.is_none() { return Err("--header pede --last-event-id".into()); }
    Ok(parsed)
}

fn url(base: &str, args: &Args) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(base).map_err(|error| format!("endereço do servidor: {error}"))?;
    let (path, query) = match args.follow {
        Some(_) => ("events", args.last_event_id.as_deref().filter(|_| !args.header).map(|id| ("last_event_id", id))),
        None => ("history", args.limit.as_deref().map(|limit| ("limit", limit))),
    };
    url.path_segments_mut().map_err(|()| "endereço do servidor sem caminho".to_owned())?
        .extend(["api", "sessions", args.session.as_str(), path]);
    if let Some((key, value)) = query { url.query_pairs_mut().append_pair(key, value); }
    // Só observa: o servidor não o conta como app que responde permissão.
    if args.follow.is_some() { url.query_pairs_mut().append_pair("observe", "1"); }
    Ok(url)
}

async fn run(args: Args, server: impl FnOnce() -> Result<(String, String), String>) -> Result<(), String> {
    let (base, token) = server()?;
    let client = reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_secs(10)).build().map_err(|error| format!("cliente HTTP: {error}"))?;
    let mut request = client.get(url(&base, &args)?).bearer_auth(&token);
    if let Some(id) = args.last_event_id.as_deref().filter(|_| args.header) { request = request.header("last-event-id", id); }
    // Um prazo só para cabeçalhos e corpo da consulta finita (o /history de conversa longa demora); o SSE tem o do --follow.
    let finite = tokio::time::Instant::now() + Duration::from_secs(120);
    let late = || format!("servidor não respondeu em 120 s ({base})");
    let mut response = tokio::time::timeout_at(finite, request.send()).await.map_err(|_| late())?
        .map_err(|error| format!("servidor não respondeu em {base}: {}", error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        let body = tokio::time::timeout_at(finite, response.text()).await.map_err(|_| late())?
            .map_err(|error| format!("HTTP {status}, corpo ilegível: {}", error.without_url()))?;
        return Err(format!("HTTP {status}: {body}"));
    }
    let mut stdout = std::io::stdout().lock();
    let Some(seconds) = args.follow else {
        let body = tokio::time::timeout_at(finite, response.bytes()).await.map_err(|_| late())?
            .map_err(|error| format!("leitura: {}", error.without_url()))?;
        stdout.write_all(&body).and_then(|()| stdout.write_all(b"\n")).map_err(|error| error.to_string())?;
        return Ok(());
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    loop {
        match tokio::time::timeout_at(deadline, response.chunk()).await {
            Err(_) => return Ok(()),
            Ok(Ok(None)) => return Err(format!("o servidor fechou o stream antes de {seconds} s")),
            Ok(Ok(Some(chunk))) => stdout.write_all(&chunk).and_then(|()| stdout.flush()).map_err(|error| error.to_string())?,
            Ok(Err(error)) => return Err(format!("SSE caiu: {}", error.without_url())),
        }
    }
}

/// `server`: endereço e senha do dono, resolvidos só depois do `--help` e da leitura dos argumentos.
pub fn cli(args: &[String], server: impl FnOnce() -> Result<(String, String), String>) -> std::process::ExitCode {
    if args.iter().any(|arg| matches!(arg.as_str(), "--help" | "-h")) {
        println!("{USAGE}");
        return std::process::ExitCode::SUCCESS;
    }
    let args = match parse(args) {
        Ok(args) => args,
        Err(error) => { eprintln!("hangar-server history: {error}\n{USAGE}"); return 2.into(); }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => { eprintln!("hangar-server history: runtime: {:?}", error.kind()); return 1.into(); }
    };
    match runtime.block_on(run(args, server)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => { eprintln!("hangar-server history: {error}"); 1.into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        parse(&list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn follow_only_observes_and_the_cursor_goes_where_it_was_asked() {
        let query = url("http://127.0.0.1:8765", &args(&["s", "--follow", "5", "--last-event-id", "k:10"]).unwrap()).unwrap();
        assert_eq!(query.as_str(), "http://127.0.0.1:8765/api/sessions/s/events?last_event_id=k%3A10&observe=1");
        let header = url("http://127.0.0.1:8765", &args(&["s", "--follow", "--last-event-id", "k:10", "--header"]).unwrap()).unwrap();
        assert_eq!(header.as_str(), "http://127.0.0.1:8765/api/sessions/s/events?observe=1");
        let history = url("http://127.0.0.1:8765", &args(&["s", "--limit", "60"]).unwrap()).unwrap();
        assert_eq!(history.as_str(), "http://127.0.0.1:8765/api/sessions/s/history?limit=60");
    }

    #[test]
    fn combinations_without_effect_are_refused() {
        assert_eq!(args(&["42", "--follow", "3"]).unwrap().follow, Some(3), "sessão de nome numérico vem antes");
        let after = args(&["--follow", "30", "minha"]).unwrap();
        assert_eq!((after.session.as_str(), after.follow), ("minha", Some(30)), "o número depois de --follow é a duração");
        assert!(args(&["s", "--follow", "0"]).is_err());
        assert!(args(&["s", "--last-event-id", "k:1"]).is_err());
        assert!(args(&["s", "--follow", "--limit", "5"]).is_err());
        assert!(args(&["s", "--follow", "--header"]).is_err());
    }
}
