//! Framing binário sobre stream local: `[u32 big-endian tamanho][JSON UTF-8]`.
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::ChannelError;

/// Tamanho máximo de um único quadro no fio (256 KiB).
pub const MAX_FRAME_BYTES: usize = 256 * 1024;

/// Serializa `message` em JSON UTF-8 e escreve `[len: u32 BE][payload]` com flush.
///
/// # Errors
///
/// - [`ChannelError::InvalidFrame`] se `message` não serializar em JSON.
/// - [`ChannelError::FrameTooLarge`] se o JSON ultrapassar [`MAX_FRAME_BYTES`].
/// - [`ChannelError::Io`] em falha de escrita no transporte.
pub async fn write_frame<W, T>(writer: &mut W, message: &T) -> Result<(), ChannelError>
where
    W: AsyncWrite + Unpin,
    T: Serialize + ?Sized,
{
    let payload = serde_json::to_vec(message)?;
    if payload.is_empty() || payload.len() > MAX_FRAME_BYTES {
        return Err(ChannelError::FrameTooLarge(payload.len()));
    }
    let len = u32::try_from(payload.len()).map_err(|_| ChannelError::FrameTooLarge(payload.len()))?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Lê o próximo quadro JSON do transporte. Devolve `Ok(None)` em EOF limpo no limite de quadro.
///
/// # Errors
///
/// - [`ChannelError::FrameTooLarge`] se o comprimento anunciado for `0` ou maior que [`MAX_FRAME_BYTES`].
/// - [`ChannelError::InvalidFrame`] se o corpo não for JSON válido para `T`.
/// - [`ChannelError::Io`] em erro de leitura ou EOF no meio de um quadro.
pub async fn read_frame<R, T>(reader: &mut R) -> Result<Option<T>, ChannelError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut header = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        let n = reader.read(&mut header[read_so_far..]).await?;
        if n == 0 {
            return if read_so_far == 0 {
                Ok(None)
            } else {
                Err(ChannelError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "EOF no meio do cabeçalho de 4 bytes",
                )))
            };
        }
        read_so_far += n;
    }
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(ChannelError::FrameTooLarge(len));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    let value = serde_json::from_slice(&buf)?;
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn roundtrip_frame_and_clean_eof() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let msg = serde_json::json!({"type": "ping", "ts": 42});
        write_frame(&mut client, &msg).await.expect("write");
        drop(client);

        let got: Option<serde_json::Value> = read_frame(&mut server).await.expect("read");
        assert_eq!(got, Some(msg));
        let eof: Option<serde_json::Value> = read_frame(&mut server).await.expect("eof");
        assert_eq!(eof, None);
    }

    #[tokio::test]
    async fn rejects_oversized_and_zero_length_frames() {
        let (mut client, mut server) = tokio::io::duplex(64);
        client.write_all(&0u32.to_be_bytes()).await.unwrap();
        let err = read_frame::<_, serde_json::Value>(&mut server).await.unwrap_err();
        assert!(matches!(err, ChannelError::FrameTooLarge(0)));

        let too_big = (MAX_FRAME_BYTES as u32) + 1;
        client.write_all(&too_big.to_be_bytes()).await.unwrap();
        let err = read_frame::<_, serde_json::Value>(&mut server).await.unwrap_err();
        assert!(matches!(err, ChannelError::FrameTooLarge(n) if n == MAX_FRAME_BYTES + 1));
    }
}
