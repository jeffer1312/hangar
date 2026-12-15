//! Chave e cifra do canal de controle do frp (`golib/crypto`, com o sal `frp` que o `frpc` fixa).

use std::io;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use aes::Aes128;
use cfb_mode::cipher::KeyIvInit;
use cfb_mode::{BufDecryptor, BufEncryptor};
use md5::{Digest, Md5};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub const KEY_LEN: usize = 16;
const IV_LEN: usize = 16;
const CHANNEL_SALT: &[u8] = b"frp";
const CHANNEL_ITERATIONS: NonZeroU32 = NonZeroU32::new(64).unwrap();

/// Escreve o IV aleatório e depois o fluxo em AES-128-CFB, como o `crypto.Writer` do golib.
pub struct CryptoWriter<W> {
    inner: W,
    cipher: BufEncryptor<Aes128>,
    // Já cifrado e ainda não aceito por `inner`; começa com o IV.
    pending: Vec<u8>,
    sent: usize,
}

/// Lê o IV que o outro lado manda primeiro e decifra o resto em fluxo.
pub struct CryptoReader<R> {
    inner: R,
    state: ReadState,
}

enum ReadState {
    Iv { key: [u8; KEY_LEN], iv: [u8; IV_LEN], read: usize },
    Stream(BufDecryptor<Aes128>),
}

impl<W: AsyncWrite + Unpin> CryptoWriter<W> {
    pub fn new(inner: W, key: &[u8; KEY_LEN]) -> io::Result<Self> {
        let mut iv = [0u8; IV_LEN];
        SystemRandom::new().fill(&mut iv).map_err(|_| io::Error::other("sem fonte de aleatoriedade para o IV"))?;
        Ok(Self::with_iv(inner, key, iv))
    }

    fn with_iv(inner: W, key: &[u8; KEY_LEN], iv: [u8; IV_LEN]) -> Self {
        Self { inner, cipher: BufEncryptor::new(key.into(), &iv.into()), pending: iv.to_vec(), sent: 0 }
    }

    pub fn into_inner(self) -> W {
        self.inner
    }

    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.sent < self.pending.len() {
            let n = ready!(Pin::new(&mut self.inner).poll_write(cx, &self.pending[self.sent..]))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.sent += n;
        }
        self.pending.clear();
        self.sent = 0;
        Poll::Ready(Ok(()))
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for CryptoWriter<W> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        ready!(this.poll_drain(cx))?;
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        this.pending.extend_from_slice(buf);
        this.cipher.encrypt(&mut this.pending);
        // Os bytes já entraram na cifra e contam como escritos; o que `inner` não aceitar agora
        // sai no próximo write ou flush.
        if let Poll::Ready(Err(e)) = this.poll_drain(cx) {
            return Poll::Ready(Err(e));
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(self.poll_drain(cx))?;
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(self.poll_drain(cx))?;
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl<R: AsyncRead + Unpin> CryptoReader<R> {
    pub fn new(inner: R, key: &[u8; KEY_LEN]) -> Self {
        Self { inner, state: ReadState::Iv { key: *key, iv: [0; IV_LEN], read: 0 } }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for CryptoReader<R> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        loop {
            match &mut this.state {
                ReadState::Iv { key, iv, read } => {
                    let mut iv_buf = ReadBuf::new(&mut iv[*read..]);
                    ready!(Pin::new(&mut this.inner).poll_read(cx, &mut iv_buf))?;
                    let n = iv_buf.filled().len();
                    if n == 0 {
                        // Fechou sem mandar nada: fim normal; no meio do IV, conexão cortada.
                        return Poll::Ready(if *read == 0 { Ok(()) } else { Err(io::ErrorKind::UnexpectedEof.into()) });
                    }
                    *read += n;
                    if *read == IV_LEN {
                        this.state = ReadState::Stream(BufDecryptor::new((&*key).into(), (&*iv).into()));
                    }
                }
                ReadState::Stream(cipher) => {
                    let before = buf.filled().len();
                    ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
                    cipher.decrypt(&mut buf.filled_mut()[before..]);
                    return Poll::Ready(Ok(()));
                }
            }
        }
    }
}

/// `hex(md5(token + timestamp))`, o `privilege_key` do Login e do Ping.
pub fn privilege_key(token: &str, timestamp: i64) -> String {
    let digest = Md5::digest(format!("{token}{timestamp}"));
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Chave AES-128 do canal: PBKDF2-HMAC-SHA1 do token com sal `frp` e 64 iterações.
pub fn channel_key(token: &str) -> [u8; KEY_LEN] {
    let mut key = [0u8; KEY_LEN];
    pbkdf2_sha1(token.as_bytes(), CHANNEL_SALT, CHANNEL_ITERATIONS, &mut key);
    key
}

fn pbkdf2_sha1(password: &[u8], salt: &[u8], iterations: NonZeroU32, out: &mut [u8]) {
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA1, iterations, salt, password, out);
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use std::num::NonZeroU32;

    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    const NIST_KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
    const NIST_IV: &str = "000102030405060708090a0b0c0d0e0f";
    const NIST_PLAIN: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51\
                              30c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";
    const NIST_CIPHER: &str = "3b3fd92eb72dad20333449f8e83cfb4ac8a64537a0b3a93fcde3cdad9f1ce58b\
                               26751f67a3cbb140b1808cf187a4f4dfc04b05357c5d1c0eeac4c66f9ff7f2e6";

    fn nist_key() -> [u8; KEY_LEN] {
        unhex(NIST_KEY).try_into().unwrap()
    }

    #[test]
    fn privilege_key_is_md5_of_token_and_timestamp() {
        // printf 'abc1700000000' | md5sum
        assert_eq!(privilege_key("abc", 1_700_000_000), "22bd6333f840eeeee03ad14f75fd96ac");
    }

    #[test]
    fn pbkdf2_matches_rfc_6070() {
        let mut out = [0u8; 20];
        pbkdf2_sha1(b"password", b"salt", NonZeroU32::new(1).unwrap(), &mut out);
        assert_eq!(out.to_vec(), unhex("0c60c80f961f0e71f3a9b524af6012062fe037a6"));
        pbkdf2_sha1(b"password", b"salt", NonZeroU32::new(4096).unwrap(), &mut out);
        assert_eq!(out.to_vec(), unhex("4b007901b765489abead49d926f721d065a429c1"));
    }

    #[test]
    fn channel_key_uses_frp_salt_and_64_iterations() {
        // hashlib.pbkdf2_hmac('sha1', b'abc', b'frp', 64, 16)
        assert_eq!(channel_key("abc").to_vec(), unhex("62e5ed67fdd04e5f1f71d779ceb9667f"));
    }

    #[tokio::test]
    async fn write_encrypts_like_nist_f_3_13() {
        let iv: [u8; 16] = unhex(NIST_IV).try_into().unwrap();
        let mut w = CryptoWriter::with_iv(Vec::new(), &nist_key(), iv);
        let plain = unhex(NIST_PLAIN);
        // Pedaços fora do tamanho de bloco: a cifra segue em fluxo entre escritas.
        for part in [&plain[..1], &plain[1..16], &plain[16..33], &plain[33..]] {
            w.write_all(part).await.unwrap();
        }
        w.flush().await.unwrap();
        let mut expected = unhex(NIST_IV);
        expected.extend(unhex(NIST_CIPHER));
        assert_eq!(w.into_inner(), expected);
    }

    #[tokio::test]
    async fn read_decrypts_like_nist_f_3_13() {
        let mut wire = unhex(NIST_IV);
        wire.extend(unhex(NIST_CIPHER));
        let mut r = CryptoReader::new(&wire[..], &nist_key());
        let mut plain = Vec::new();
        r.read_to_end(&mut plain).await.unwrap();
        assert_eq!(plain, unhex(NIST_PLAIN));
    }

    #[tokio::test]
    async fn round_trip_with_writes_of_1_15_and_17_bytes() {
        let key = channel_key("token-de-teste");
        let (a, b) = tokio::io::duplex(1024);
        let mut w = CryptoWriter::new(a, &key).unwrap();
        let msgs: [&[u8]; 3] = [b"a", b"quinze-bytes-ok", b"dezessete-bytes!!"];
        for m in msgs {
            w.write_all(m).await.unwrap();
        }
        w.shutdown().await.unwrap();
        let mut got = Vec::new();
        CryptoReader::new(b, &key).read_to_end(&mut got).await.unwrap();
        assert_eq!(got, msgs.concat());
    }

    #[tokio::test]
    async fn iv_changes_per_channel() {
        let key = channel_key("token-de-teste");
        let mut first = CryptoWriter::new(Vec::new(), &key).unwrap();
        let mut second = CryptoWriter::new(Vec::new(), &key).unwrap();
        first.write_all(b"igual").await.unwrap();
        second.write_all(b"igual").await.unwrap();
        assert_ne!(first.into_inner(), second.into_inner());
    }
}
