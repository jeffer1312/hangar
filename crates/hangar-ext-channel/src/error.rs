//! Tipos de erro do canal IPC externo (`hangar-ext-channel`).
use std::io;

use thiserror::Error;

/// Erros devolvidos pelas operações de transporte, framing e protocolo do canal IPC externo.
#[derive(Debug, Error)]
pub enum ChannelError {
    /// Falha de leitura, escrita ou criação do socket/pipe.
    #[error("falha de I/O no canal IPC: {0}")]
    Io(#[from] io::Error),

    /// Quadro acima do limite permitido (`MAX_FRAME_BYTES`) ou vazio.
    #[error("quadro IPC inválido: tamanho {0} bytes fora do intervalo permitido")]
    FrameTooLarge(usize),

    /// JSON inválido em um quadro recebido.
    #[error("quadro JSON inválido no canal IPC: {0}")]
    InvalidFrame(#[from] serde_json::Error),

    /// Conexão encerrada pelo par antes de completar o quadro ou o handshake.
    #[error("conexão IPC encerrada")]
    Closed,

    /// Token recusado durante o `register`.
    #[error("token de autenticação recusado no canal IPC")]
    AuthRejected,

    /// Handshake inválido (primeira mensagem não é `register`, versão incompatível ou campos obrigatórios vazios).
    #[error("handshake inválido no canal IPC: {0}")]
    InvalidHandshake(String),
}
