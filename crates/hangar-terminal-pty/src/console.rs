//! Um programa de tela num pseudoterminal só do servidor, sem multiplexador nem janela: o `agy` da voz no Windows, onde o
//! psmux não leva texto livre no comando. Ninguém vê a tela; o servidor só digita. No Windows o servidor roda num Job que
//! mata o grupo, e o programa nasce dentro dele: nem a queda do servidor o deixa órfão.
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use bytes::Bytes;
use portable_pty::CommandBuilder;
use tokio::sync::mpsc;

use crate::pty::{self, Opened, Pty};

const COLS: u16 = 200;
const ROWS: u16 = 50;
/// A pergunta da posição do cursor: o conhost só sobe o programa depois da resposta.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_ANSWER: &[u8] = b"\x1b[1;1R";
/// Apaga o que ficou na linha: o programa que ainda sobe pode perder o Enter anterior.
const CLEAR_LINE: &[u8] = &[0x15; 4];

pub struct Program {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// O ambiente inteiro: nada é herdado.
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
}

/// O programa rodando. Largar mata o programa sem esperar; [`Console::close`] espera.
pub struct Console {
    /// Na trava só para a tela poder ser dividida entre tarefas: o pseudoterminal não é `Sync`.
    pty: Mutex<Option<Pty>>,
    input: mpsc::Sender<Bytes>,
}

impl Console {
    /// Bloqueante: chamar em `spawn_blocking`.
    ///
    /// # Errors
    ///
    /// O código do pseudoterminal ou do programa que não abriu.
    pub fn open(program: &Program) -> Result<Self, &'static str> {
        let mut command = CommandBuilder::new(&program.program);
        command.args(&program.args);
        command.env_clear();
        for (key, value) in &program.env { command.env(key, value); }
        command.cwd(&program.cwd);
        let Opened { pty, output, input, .. } = pty::spawn(command, COLS, ROWS, Arc::new(()), false)?;
        let console = Self { pty: Mutex::new(Some(pty)), input: input.clone() };
        // Sem a thread o conhost espera para sempre; largar o `console` aqui já mata o programa.
        std::thread::Builder::new().name("console-read".into()).spawn(move || answer_queries(output, &input)).map_err(|_| "pty_thread")?;
        Ok(console)
    }

    /// Limpa a linha, digita `text` e Enter.
    ///
    /// # Errors
    ///
    /// O programa que já fechou.
    pub async fn send_line(&self, text: &str) -> Result<(), &'static str> {
        let line = [CLEAR_LINE, text.as_bytes(), b"\r"].concat();
        self.input.send(Bytes::from(line)).await.map_err(|_| "input_write_failed")
    }

    /// Mata o programa e espera ele sair.
    ///
    /// # Errors
    ///
    /// O programa que não saiu no prazo.
    pub async fn close(self) -> Result<(), &'static str> {
        let pty = self.take();
        match pty { Some(pty) => pty::close(pty).await.map(|_| ()), None => Ok(()) }
    }
}

impl Console {
    fn take(&self) -> Option<Pty> { self.pty.lock().unwrap_or_else(PoisonError::into_inner).take() }
}

impl Drop for Console {
    fn drop(&mut self) { if let Some(pty) = self.take() { pty::discard(pty); } }
}

/// Joga a tela fora e responde à pergunta do cursor, também partida entre duas leituras.
fn answer_queries(mut output: mpsc::Receiver<Bytes>, input: &mpsc::Sender<Bytes>) {
    let mut tail: Vec<u8> = Vec::new();
    while let Some(chunk) = output.blocking_recv() {
        tail.extend_from_slice(&chunk);
        for _ in tail.windows(CURSOR_QUERY.len()).filter(|window| *window == CURSOR_QUERY) {
            if input.blocking_send(Bytes::from_static(CURSOR_ANSWER)).is_err() { return; }
        }
        let keep = tail.len().saturating_sub(CURSOR_QUERY.len() - 1);
        tail.drain(..keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_cursor_query_is_answered_even_when_split() {
        let (screen, output) = mpsc::channel(8);
        let (input, mut typed) = mpsc::channel(8);
        for chunk in ["\x1b[2Joi\x1b[", "6n", "texto\x1b[6n", "fim"] { screen.send(Bytes::from_static(chunk.as_bytes())).await.unwrap(); }
        drop(screen);
        tokio::task::spawn_blocking(move || answer_queries(output, &input)).await.unwrap();
        let mut answers = 0;
        while let Some(answer) = typed.recv().await { assert_eq!(&*answer, CURSOR_ANSWER); answers += 1; }
        assert_eq!(answers, 2);
    }

    /// O programa de verdade recebe só o ambiente dado e a linha digitada, e o `close` não o deixa vivo.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_program_gets_only_its_environment_and_the_typed_line() {
        use tokio::io::AsyncReadExt as _;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let script = format!("read -r line; {{ echo \"$line\"; env; }} > /dev/tcp/127.0.0.1/{port}; exec sleep 600");
        let program = Program { program: "/bin/bash".into(), args: vec!["--norc".into(), "-c".into(), script],
            env: vec![("PATH".into(), "/usr/bin:/bin".into()), ("MARCA".into(), "x y".into())], cwd: "/".into() };
        let console = tokio::task::spawn_blocking(move || Console::open(&program)).await.unwrap().unwrap();
        console.send_line("/voice live").await.unwrap();
        let text = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut text = String::new();
            stream.read_to_string(&mut text).await.unwrap();
            text
        }).await.expect("o programa leu a linha");
        assert_eq!(text.lines().next(), Some("/voice live"));
        assert!(text.lines().any(|l| l == "MARCA=x y") && !text.lines().any(|l| l.starts_with("HOME=")), "{text}");
        console.close().await.unwrap();
    }
}
