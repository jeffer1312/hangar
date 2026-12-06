//! `hangar-server history`: diagnóstico do que o servidor em execução devolve para uma conversa, o
//! `/history` e, com `--follow`, o SSE `/events` cru. A senha do dono vem do `.env` e nunca é impressa.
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
                // Sem a sessão ainda, o número seguinte é ela, não a duração.
                let seconds = args.get(at + 1).filter(|_| !parsed.session.is_empty()).and_then(|value| value.parse::<u64>().ok());
                if seconds.is_some() { at += 1; }
                parsed.follow = Some(seconds.unwrap_or(10));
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
    Ok(url)
}

async fn run(args: Args) -> Result<(), String> {
    let (base, token) = crate::connectors_cli::local_server()?;
    let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).build().map_err(|error| format!("cliente HTTP: {error}"))?;
    let mut request = client.get(url(&base, &args)?).bearer_auth(&token);
    if let Some(id) = args.last_event_id.as_deref().filter(|_| args.header) { request = request.header("last-event-id", id); }
    // O /history inteiro de conversa longa demora; o SSE tem o prazo do --follow.
    let mut response = tokio::time::timeout(Duration::from_secs(120), request.send()).await
        .map_err(|_| format!("servidor não respondeu em 120 s ({base})"))?
        .map_err(|error| format!("servidor não respondeu em {base}: {}", error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.map_err(|error| format!("HTTP {status}, corpo ilegível: {}", error.without_url()))?;
        return Err(format!("HTTP {status}: {body}"));
    }
    let mut stdout = std::io::stdout().lock();
    let Some(seconds) = args.follow else {
        let body = response.bytes().await.map_err(|error| format!("leitura: {}", error.without_url()))?;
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

pub fn cli(args: &[String]) -> std::process::ExitCode {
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
    match runtime.block_on(run(args)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => { eprintln!("hangar-server history: {error}"); 1.into() }
    }
}
