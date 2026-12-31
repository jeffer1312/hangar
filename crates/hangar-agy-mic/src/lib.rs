//! O microfone falso do `agy` na ligação do número de agente: o servidor `JETSKI-AUDIO/1` para onde
//! `ANTIGRAVITY_MIC=127.0.0.1:<porta>` aponta o `/voice live`. A Google não documenta o protocolo; ele
//! foi lido entre o `agy` e o `agy mic-serve` verdadeiro:
//!
//! - Microfone: o `agy` conecta e não diz nada; o servidor manda PCM s16le mono 16 kHz sem parar.
//! - Alto-falante: o `agy` diz `JETSKI-AUDIO/1 speaker rate=24000\n`, recebe `\nJETSKI-AUDIO/1 OK\n`
//!   e manda quadros `'A'` + u32 LE do tamanho + PCM s16le mono 24 kHz. O quadro `'C'` diz que a pessoa o interrompeu:
//!   o que ainda não tocou se perde.
//!
//! O áudio do WhatsApp entra por [`AgyMic::hear`] e sai na hora pelo microfone; sem ele, sai silêncio
//! no ritmo real, que o Gemini precisa para ver o fim da fala. A fala do agy desce a 16 kHz e vai ao
//! [`SpeechSink`] conforme chega, sem esperar o quadro inteiro.
#![forbid(unsafe_code)]

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};

/// Taxa do microfone: a mesma da ligação.
pub const MIC_RATE: u32 = 16_000;
/// Taxa da fala do agy, antes de descer a [`MIC_RATE`].
pub const SPEAKER_RATE: u32 = 24_000;
/// O período do silêncio no microfone.
pub const PERIOD: Duration = Duration::from_millis(20);
const PERIOD_SAMPLES: usize = 320;
/// A saudação aceita, sem o `\n`: outra versão do protocolo ou outra taxa não é entendida aqui.
const GREETING: &[u8] = b"JETSKI-AUDIO/1 speaker rate=24000";
const GREETING_OK: &[u8] = b"\nJETSKI-AUDIO/1 OK\n";
/// O alto-falante saúda logo ao abrir e o microfone nunca diz nada: quem ficou calado este tempo é o
/// microfone.
const GREETING_WAIT: Duration = Duration::from_millis(700);
const GREETING_MAX: usize = 128;
/// O começo de toda saudação: a conexão já tomada por microfone que diz isto era o alto-falante atrasado.
const GREETING_PREFIX: &[u8] = b"JETSKI-AUDIO/";
/// Quadros do WhatsApp, de 60 ms, à espera do microfone (cerca de 1 s); cheio, o novo se perde.
const HEARD_BUFFER: usize = 16;
/// Áudio mandado além do relógio que ainda adia o silêncio: cobre um quadro do WhatsApp atrasado. Mais
/// que isso atrasaria o silêncio que mostra ao Gemini o fim da fala.
const MAX_AHEAD: usize = 2 * 960;
/// Silêncio de um tique atrasado, no máximo: depois de o agy travar, segundos de silêncio só atrasam.
const MAX_SILENCE: usize = MIC_RATE as usize;
/// Um quadro maior que isto é protocolo que não se entende (o maior medido tem menos de 20 KB).
const MAX_FRAME: usize = 1 << 20;
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// O compasso do microfone: cada item diz quantos [`PERIOD`] passaram desde o anterior. Chamado a cada
/// conexão de microfone; o teste troca pelo relógio dele.
pub type MicClock = Arc<dyn Fn() -> BoxStream<'static, u32> + Send + Sync>;
/// Uma espera; o teste troca pela dele.
pub type Pause = Arc<dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync>;
/// O que o alto-falante do agy manda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speech<'a> {
    /// A fala já a 16 kHz, em pedaços de qualquer tamanho, na ordem em que chega.
    Pcm(&'a [i16]),
    /// A pessoa interrompeu: a fala entregue que ainda não tocou não deve tocar.
    Cleared,
}

/// Recebe a fala do agy.
pub type SpeechSink = Arc<dyn Fn(Speech<'_>) + Send + Sync>;

/// Um tique a cada [`PERIOD`] contado do começo: o tique atrasado conta os períodos que passaram e
/// não empurra os seguintes.
pub fn real_time_clock() -> MicClock {
    Arc::new(|| {
        let start = tokio::time::Instant::now();
        futures_util::stream::unfold(0_u32, move |emitted| async move {
            tokio::time::sleep_until(start + PERIOD * emitted.saturating_add(1)).await;
            let due = start.elapsed().as_nanos() / PERIOD.as_nanos();
            let due = u32::try_from(due).unwrap_or(u32::MAX).max(emitted.saturating_add(1));
            Some((due - emitted, due))
        })
        .boxed()
    })
}

pub struct MicOptions {
    pub clock: MicClock,
    /// A espera da saudação, que separa o microfone do alto-falante, e a do `accept` que falhou.
    pub pause: Pause,
    /// Quantos quadros esperam o microfone; quem manda quadro menor que o do WhatsApp pede mais.
    pub heard_buffer: usize,
}

impl Default for MicOptions {
    fn default() -> Self {
        Self { clock: real_time_clock(), pause: Arc::new(|duration| Box::pin(tokio::time::sleep(duration))), heard_buffer: HEARD_BUFFER }
    }
}

/// O que o agy tem ligado agora: sem os dois, o `/voice live` não abriu ou caiu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Links {
    pub microphone: bool,
    pub speaker: bool,
}

/// O servidor rodando em `127.0.0.1`, numa porta do sistema. Soltar ou [`AgyMic::stop`] fecha o
/// servidor e as conexões do agy.
pub struct AgyMic {
    addr: SocketAddr,
    heard: Arc<Mutex<Heard>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

/// A conexão de microfone da vez; a mais nova toma o lugar da anterior.
struct Heard {
    sender: Option<mpsc::Sender<Vec<i16>>>,
    current: u64,
    next_id: u64,
    /// O microfone que a conexão mais nova tirou da vez: volta a ela se a nova for o alto-falante que
    /// saudou atrasado. Fica vivo, mandando silêncio, até a próxima troca ou até o agy fechá-lo.
    standby: Option<(u64, mpsc::Sender<Vec<i16>>)>,
    speakers: usize,
    /// Quadros perdidos com o microfone cheio, para o aviso no fim da conexão.
    dropped: usize,
    links: watch::Sender<Links>,
}

impl Heard {
    fn new() -> Self {
        Self { sender: None, current: 0, next_id: 0, standby: None, speakers: 0, dropped: 0, links: watch::channel(Links::default()).0 }
    }

    fn take_turn(&mut self, sender: mpsc::Sender<Vec<i16>>) -> u64 {
        self.next_id += 1;
        let previous = self.sender.replace(sender);
        self.report_dropped(previous.is_some());
        self.standby = previous.map(|previous| (self.current, previous));
        self.current = self.next_id;
        self.publish();
        self.current
    }

    /// A conexão `id` deixou de ser microfone; se era a da vez, a anterior volta, se ainda estiver viva.
    fn leave(&mut self, id: u64, give_back: bool) {
        if self.current == id {
            let ours = self.sender.take();
            self.report_dropped(ours.is_some());
            if give_back && let Some((previous, sender)) = self.standby.take() && !sender.is_closed() {
                self.sender = Some(sender);
                self.current = previous;
            }
        } else if self.standby.as_ref().is_some_and(|(standby, _)| *standby == id) {
            self.standby = None;
        }
        self.publish();
    }

    /// Um aviso por conexão de microfone, com o total: por quadro inundaria o log.
    fn report_dropped(&mut self, had_connection: bool) {
        let dropped = std::mem::take(&mut self.dropped);
        if had_connection && dropped > 0 {
            tracing::warn!("microfone do agy: {dropped} quadros do WhatsApp perdidos com o agy sem ler");
        }
    }

    fn publish(&self) {
        let now = Links { microphone: self.sender.is_some(), speaker: self.speakers > 0 };
        self.links.send_if_modified(|links| std::mem::replace(links, now) != now);
    }
}

impl AgyMic {
    /// Abre o servidor; a fala do alto-falante vai para `sink`.
    pub async fn bind(sink: SpeechSink, options: MicOptions) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let heard = Arc::new(Mutex::new(Heard::new()));
        let task = tokio::spawn(serve(listener, Arc::clone(&heard), sink, options));
        Ok(Self { addr, heard, task: Mutex::new(Some(task)) })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// O valor de `ANTIGRAVITY_MIC` do agy.
    pub fn env_value(&self) -> String {
        self.addr.to_string()
    }

    /// O microfone e o alto-falante do agy ligados, mudando conforme ele conecta e fecha.
    pub fn links(&self) -> watch::Receiver<Links> {
        lock(&self.heard).links.subscribe()
    }

    /// Áudio do WhatsApp, PCM s16 mono 16 kHz, de qualquer tamanho. Sem o microfone do agy ligado, se
    /// perde: áudio guardado sairia atrasado.
    pub fn hear(&self, pcm: Vec<i16>) {
        let mut heard = lock(&self.heard);
        if let Some(sender) = heard.sender.as_ref()
            && let Err(TrySendError::Full(_)) = sender.try_send(pcm)
        {
            heard.dropped += 1;
        }
    }

    /// Fecha o servidor e espera a tarefa dele acabar.
    pub async fn stop(&self) {
        let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(task) = task {
            task.abort();
            // O fim por `abort` é o pedido.
            let _ = task.await;
        }
    }
}

impl Drop for AgyMic {
    fn drop(&mut self) {
        if let Some(task) = self.task.get_mut().unwrap_or_else(PoisonError::into_inner).as_ref() {
            task.abort();
        }
    }
}

fn lock(heard: &Mutex<Heard>) -> MutexGuard<'_, Heard> {
    heard.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn serve(listener: TcpListener, heard: Arc<Mutex<Heard>>, sink: SpeechSink, options: MicOptions) {
    let options = Arc::new(options);
    // Abortar a tarefa solta o `JoinSet`, que aborta as conexões.
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    connections.spawn(connection(stream, Arc::clone(&heard), Arc::clone(&sink), Arc::clone(&options)));
                }
                Err(error) => {
                    tracing::warn!("microfone do agy: accept falhou: {error}");
                    (options.pause)(ACCEPT_RETRY).await;
                }
            },
            Some(_) = connections.join_next() => {}
        }
    }
}

async fn connection(stream: TcpStream, heard: Arc<Mutex<Heard>>, sink: SpeechSink, options: Arc<MicOptions>) {
    if let Err(error) = stream.set_nodelay(true) {
        tracing::debug!("microfone do agy: nodelay recusado: {error}");
    }
    let (mut reader, writer) = stream.into_split();
    let mut buf = vec![0_u8; 4096];
    tokio::select! {
        biased;
        read = reader.read(&mut buf) => match read {
            Ok(0) | Err(_) => {}
            Ok(n) => {
                buf.truncate(n);
                speaker(reader, writer, buf, &sink, &heard).await;
            }
        },
        () = (options.pause)(GREETING_WAIT) => {
            if let Some((reader, writer, greeting)) = microphone(reader, writer, &heard, &options).await {
                speaker(reader, writer, greeting, &sink, &heard).await;
            }
        }
    }
}

/// Volta com a conexão quando ela se revela o alto-falante, que saudou depois da espera.
async fn microphone(mut reader: OwnedReadHalf, mut writer: OwnedWriteHalf, heard: &Mutex<Heard>, options: &MicOptions)
-> Option<(OwnedReadHalf, OwnedWriteHalf, Vec<u8>)> {
    let (sender, mut receiver) = mpsc::channel(options.heard_buffer);
    let id = lock(heard).take_turn(sender);
    tracing::info!("microfone do agy ligado");
    let mut ticks = (options.clock)();
    let mut ahead = 0_usize;
    let mut scratch = [0_u8; 512];
    let mut bytes: Vec<u8> = Vec::new();
    // Os primeiros bytes, enquanto ainda podem ser a saudação.
    let mut early = Some(Vec::new());
    loop {
        let pcm = tokio::select! {
            biased;
            chunk = receiver.recv() => match chunk {
                Some(chunk) => {
                    ahead = (ahead + chunk.len()).min(MAX_AHEAD);
                    chunk
                }
                // Outra conexão de microfone tomou o lugar desta.
                None => break,
            },
            periods = ticks.next() => {
                let Some(periods) = periods else { break };
                let due = usize::try_from(periods).unwrap_or(usize::MAX).saturating_mul(PERIOD_SAMPLES);
                let silence = due.saturating_sub(ahead).min(MAX_SILENCE);
                ahead = ahead.saturating_sub(due);
                vec![0; silence]
            },
            read = reader.read(&mut scratch) => match read {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Some(bytes) = early.as_mut() {
                        bytes.extend_from_slice(&scratch[..n]);
                        let shared = bytes.len().min(GREETING_PREFIX.len());
                        if bytes[..shared] != GREETING_PREFIX[..shared] {
                            early = None;
                        } else if shared == GREETING_PREFIX.len() {
                            tracing::warn!("microfone do agy: saudação atrasada; a conexão é o alto-falante");
                            lock(heard).leave(id, true);
                            return Some((reader, writer, early.unwrap_or_default()));
                        }
                    }
                    continue;
                }
            },
        };
        if pcm.is_empty() {
            continue;
        }
        bytes.clear();
        bytes.extend(pcm.iter().flat_map(|sample| sample.to_le_bytes()));
        if let Err(error) = writer.write_all(&bytes).await {
            tracing::debug!("microfone do agy: envio falhou: {error}");
            break;
        }
    }
    lock(heard).leave(id, false);
    tracing::info!("microfone do agy fechado");
    None
}

async fn speaker(reader: OwnedReadHalf, writer: OwnedWriteHalf, pending: Vec<u8>, sink: &SpeechSink, heard: &Mutex<Heard>) {
    let mut opened = false;
    speak(reader, writer, pending, sink, || {
        opened = true;
        let mut heard = lock(heard);
        heard.speakers += 1;
        heard.publish();
    })
    .await;
    if opened {
        let mut heard = lock(heard);
        heard.speakers -= 1;
        heard.publish();
    }
}

async fn speak(mut reader: OwnedReadHalf, mut writer: OwnedWriteHalf, mut pending: Vec<u8>, sink: &SpeechSink, opened: impl FnOnce()) {
    let mut buf = vec![0_u8; 16 * 1024];
    let rest = loop {
        if let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let rest = pending.split_off(end + 1);
            pending.pop();
            break rest;
        }
        if pending.len() > GREETING_MAX {
            break Vec::new();
        }
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => pending.extend_from_slice(&buf[..n]),
        }
    };
    if pending != GREETING {
        let shown: String = String::from_utf8_lossy(&pending).chars().take(GREETING_MAX).collect();
        tracing::warn!("microfone do agy: saudação recusada {shown:?}; o protocolo do agy mudou?");
        return;
    }
    if let Err(error) = writer.write_all(GREETING_OK).await {
        tracing::debug!("alto-falante do agy: resposta falhou: {error}");
        return;
    }
    opened();
    tracing::info!("alto-falante do agy ligado");
    let mut decoder = Decoder::default();
    let mut out = Vec::new();
    let mut data = rest;
    loop {
        if let Err(error) = decoder.push(&data, &mut out) {
            tracing::warn!("alto-falante do agy: {error}; fechando");
            break;
        }
        if std::mem::take(&mut decoder.cleared) {
            sink(Speech::Cleared);
        }
        if !out.is_empty() {
            sink(Speech::Pcm(&out));
            out.clear();
        }
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                data.clear();
                data.extend_from_slice(&buf[..n]);
            }
        }
    }
    tracing::info!("alto-falante do agy fechado");
}

/// Os quadros do alto-falante, lidos aos pedaços como chegam do socket.
#[derive(Default)]
struct Decoder {
    header: Vec<u8>,
    kind: u8,
    remaining: usize,
    /// Meia amostra no fim do pedaço anterior: os quadros `'A'` formam um fluxo só.
    odd: Option<u8>,
    samples: Vec<i16>,
    resampler: Resampler,
    /// Um `'C'` passou desde a última leitura de quem chama; o `out` já é só o que veio depois dele.
    cleared: bool,
    warned_kind: bool,
}

impl Decoder {
    fn push(&mut self, mut data: &[u8], out: &mut Vec<i16>) -> Result<(), String> {
        while !data.is_empty() {
            if self.remaining == 0 {
                let take = (5 - self.header.len()).min(data.len());
                self.header.extend_from_slice(&data[..take]);
                data = &data[take..];
                if self.header.len() < 5 {
                    break;
                }
                self.kind = self.header[0];
                let size = u32::from_le_bytes([self.header[1], self.header[2], self.header[3], self.header[4]]);
                self.header.clear();
                self.remaining = usize::try_from(size).unwrap_or(usize::MAX);
                if self.remaining > MAX_FRAME {
                    return Err(format!("quadro {:?} de {size} bytes", char::from(self.kind)));
                }
                if self.kind == b'C' {
                    out.clear();
                    (self.odd, self.resampler, self.cleared) = (None, Resampler::default(), true);
                } else if self.kind != b'A' && !self.warned_kind {
                    self.warned_kind = true;
                    tracing::warn!("alto-falante do agy: quadro {:?} desconhecido ignorado", char::from(self.kind));
                }
                continue;
            }
            let take = self.remaining.min(data.len());
            if self.kind == b'A' {
                self.pcm(&data[..take], out);
            }
            self.remaining -= take;
            data = &data[take..];
        }
        Ok(())
    }

    fn pcm(&mut self, mut bytes: &[u8], out: &mut Vec<i16>) {
        self.samples.clear();
        if let Some(low) = self.odd.take()
            && let Some((&high, rest)) = bytes.split_first()
        {
            self.samples.push(i16::from_le_bytes([low, high]));
            bytes = rest;
        }
        let (pairs, tail) = bytes.as_chunks::<2>();
        self.samples.extend(pairs.iter().map(|pair| i16::from_le_bytes(*pair)));
        self.odd = tail.first().copied();
        self.resampler.push(&self.samples, out);
    }
}

/// Meia largura do passa-baixa, em amostras a 24 kHz: múltiplo de 3 para o atraso cair inteiro a 16 kHz.
const LOW_PASS_HALF: usize = 30;
/// Abaixo dos 8 kHz que cabem a 16 kHz: o que o agy fala entre 8 e 12 kHz rebateria em 4 a 8 kHz.
const LOW_PASS_CUTOFF_HZ: f64 = 7_000.0;

/// Sinc com janela de Hamming, soma 1: a fala até uns 6,5 kHz passa inteira e acima de 7,7 kHz cai mais de 50 dB.
fn low_pass() -> Vec<f32> {
    let half = LOW_PASS_HALF as f64;
    let cutoff = 2.0 * LOW_PASS_CUTOFF_HZ / f64::from(SPEAKER_RATE);
    let taps: Vec<f64> = (0..=2 * LOW_PASS_HALF)
        .map(|n| {
            let x = n as f64 - half;
            let sinc = if n == LOW_PASS_HALF { 1.0 } else { (std::f64::consts::PI * cutoff * x).sin() / (std::f64::consts::PI * cutoff * x) };
            let window = 0.54 + 0.46 * (std::f64::consts::PI * x / half).cos();
            sinc * window
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    taps.iter().map(|tap| (tap / sum) as f32).collect()
}

/// 24 kHz para 16 kHz: o passa-baixa e depois a interpolação linear, que de cada três amostras tira duas,
/// a primeira e a média das outras duas. A sobra menor que três espera o próximo pedaço.
struct Resampler {
    taps: Vec<f32>,
    /// As últimas amostras de entrada, que o filtro ainda usa; começa em silêncio.
    history: Vec<f32>,
    pending: Vec<f32>,
}

impl Default for Resampler {
    fn default() -> Self {
        let taps = low_pass();
        Self { history: vec![0.0; taps.len() - 1], taps, pending: Vec::new() }
    }
}

impl Resampler {
    fn push(&mut self, input: &[i16], out: &mut Vec<i16>) {
        self.history.extend(input.iter().map(|sample| f32::from(*sample)));
        let len = self.taps.len();
        for window in self.history.windows(len) {
            self.pending.push(window.iter().zip(&self.taps).map(|(sample, tap)| sample * tap).sum());
        }
        let keep = self.history.len().min(len - 1);
        self.history.drain(..self.history.len() - keep);
        let (triples, _) = self.pending.as_chunks::<3>();
        for [first, second, third] in triples {
            out.push(to_i16(*first));
            out.push(to_i16((second + third) / 2.0));
        }
        let used = triples.len() * 3;
        self.pending.drain(..used);
    }
}

fn to_i16(sample: f32) -> i16 {
    sample.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}
