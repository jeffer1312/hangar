//! Servidor mínimo da fixture: valida os argumentos e recebe áudio sem depender do Whisper real.
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, path::PathBuf};

fn optional_argument(name: &str) -> Option<String> {
    let args: Vec<_> = std::env::args().collect();
    args.windows(2).find(|pair| pair[0] == name).map(|pair| pair[1].clone())
}

fn argument(name: &str) -> String {
    optional_argument(name).unwrap()
}

/// Conexão que o cliente larga no meio (a checagem de saúde desiste sob carga) não derruba o servidor.
fn reply(mut stream: TcpStream, gate: Option<u16>) -> std::io::Result<()> {
    let mut received = Vec::new();
    let mut buffer = [0; 4096];
    let end;
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 { return Ok(()); }
        received.extend_from_slice(&buffer[..count]);
        if let Some(found) = received.windows(4).position(|part| part == b"\r\n\r\n") { end = found + 4; break; }
    }
    let headers = String::from_utf8_lossy(&received[..end]).to_string();
    let length = headers.lines().find_map(|line| line.split_once(':')
        .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())).unwrap_or(0);
    while received.len() < end + length {
        let count = stream.read(&mut buffer)?;
        if count == 0 { break; }
        received.extend_from_slice(&buffer[..count]);
    }
    let (status, body) = if headers.starts_with("GET /health ") { (200, "{\"status\":\"ok\"}") }
        else if headers.starts_with("POST /inference ") && received[end..].windows(4).any(|p| p == b"RIFF") {
            if let Some(port) = gate {
                let mut control = TcpStream::connect(("127.0.0.1", port))?;
                control.write_all(b"I")?;
                control.read_exact(&mut [0])?;
            }
            (200, "{\"text\":\"Transcrição local em português.\"}")
        } else { (400, "{\"error\":\"pedido incompatível\"}") };
    write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn main() {
    assert_eq!(argument("--host"), "127.0.0.1");
    assert!(std::env::args().any(|a| a == "--no-gpu"));
    assert_eq!(argument("--language"), "pt");
    let model = PathBuf::from(argument("--model"));
    assert!(model.is_file());
    let starts = model.with_extension("starts");
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&starts).unwrap();
    writeln!(file, "{}", std::process::id()).unwrap();
    if let Some(threads) = optional_argument("--threads") {
        std::fs::write(model.with_extension("threads"), threads).unwrap();
    }
    let model_text = std::fs::read_to_string(&model).unwrap_or_default();
    // `exit-first`: a primeira partida sai antes de escutar, como quando a porta reservada foi tomada.
    if model_text == "exit-first"
        && std::fs::read_to_string(&starts).unwrap().lines().count() == 1 {
        std::process::exit(1);
    }
    // `start-gate:<porta>`: avisa que o boot começou e espera sinal antes de abrir a porta HTTP.
    if let Some(port) = model_text.strip_prefix("start-gate:").and_then(|value| value.trim().parse::<u16>().ok()) {
        let mut control = TcpStream::connect(("127.0.0.1", port)).unwrap();
        control.write_all(b"S").unwrap();
        control.read_exact(&mut [0]).unwrap();
    }
    let listener = TcpListener::bind(format!("127.0.0.1:{}", argument("--port"))).unwrap();
    // `.listening`: as partidas que chegaram a escutar (a reservada pode ter sido tomada antes).
    let mut listening = std::fs::OpenOptions::new().create(true).append(true).open(model.with_extension("listening")).unwrap();
    writeln!(listening, "{}", std::process::id()).unwrap();
    let gate = model_text.strip_prefix("hold:").and_then(|value| value.parse().ok());
    for stream in listener.incoming().flatten() { let _ = reply(stream, gate); }
}
