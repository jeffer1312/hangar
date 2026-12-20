//! O microfone falso do agy contra um agy de mentira no loopback: o microfone contínuo, a fala gravada
//! no piloto da ligação descendo a 16 kHz e a saudação.
//!
//! Fixtures gravadas no piloto, entre o `agy` e o `agy mic-serve` verdadeiro:
//! - `agy-speaker.bin`: o começo do que o `agy` mandou na conexão de alto-falante, a saudação e os
//!   dois primeiros quadros `'A'` (17 762 e 8 496 bytes de PCM a 24 kHz).
//! - `whatsapp-frame.pcm`: 60 ms do áudio a 16 kHz que o piloto pôs no microfone.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt as _;
use hangar_agy_mic::{AgyMic, MicClock, MicOptions, Pause, SpeechSink};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// Teto das esperas por sinal: só estoura se o servidor travar.
const CEILING: Duration = Duration::from_secs(10);
const SPEAKER: &[u8] = include_bytes!("fixtures/agy-speaker.bin");
const GREETING_LEN: usize = 34;
const FIRST_FRAME: usize = 17_762;
const WHATSAPP_FRAME: &[u8] = include_bytes!("fixtures/whatsapp-frame.pcm");
/// A resposta do `agy mic-serve` à saudação (C6).
const OK: &[u8] = b"\nJETSKI-AUDIO/1 OK\n";

fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect()
}

/// O alto-falante que nunca acha a saudação demorada: toda conexão do teste é alto-falante.
fn never() -> Pause {
    Arc::new(|_| Box::pin(std::future::pending()))
}

/// Toda conexão calada é microfone logo de cara.
fn at_once() -> Pause {
    Arc::new(|_| Box::pin(std::future::ready(())))
}

fn no_ticks() -> MicClock {
    Arc::new(|| futures_util::stream::pending().boxed())
}

/// Guarda a fala que chega ao motor e conta as amostras.
struct Spoken {
    samples: Arc<Mutex<Vec<i16>>>,
    count: watch::Receiver<usize>,
}

fn recorder() -> (SpeechSink, Spoken) {
    let samples = Arc::new(Mutex::new(Vec::new()));
    let (counter, count) = watch::channel(0);
    let kept = Arc::clone(&samples);
    let sink: SpeechSink = Arc::new(move |pcm: &[i16]| {
        let mut kept = kept.lock().unwrap();
        kept.extend_from_slice(pcm);
        counter.send_replace(kept.len());
    });
    (sink, Spoken { samples, count })
}

impl Spoken {
    async fn wait(&mut self, at_least: usize) -> Vec<i16> {
        tokio::time::timeout(CEILING, self.count.wait_for(|count| *count >= at_least))
            .await
            .expect("fala a tempo")
            .expect("servidor vivo");
        self.samples.lock().unwrap().clone()
    }
}

async fn speaker_server() -> (AgyMic, Spoken) {
    let (sink, spoken) = recorder();
    let mic = AgyMic::bind(sink, MicOptions { clock: no_ticks(), pause: never() }).await.expect("servidor");
    (mic, spoken)
}

/// Abre o alto-falante com a saudação gravada e confere o OK.
async fn open_speaker(mic: &AgyMic) -> TcpStream {
    let mut agy = TcpStream::connect(mic.addr()).await.expect("conexão");
    agy.write_all(&SPEAKER[..GREETING_LEN]).await.expect("saudação");
    let mut ok = vec![0; OK.len()];
    tokio::time::timeout(CEILING, agy.read_exact(&mut ok)).await.expect("OK a tempo").expect("OK");
    assert_eq!(ok, OK);
    agy
}

/// O que o servidor manda até fechar a conexão.
async fn until_closed(agy: &mut TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    let mut buf = [0_u8; 256];
    loop {
        match tokio::time::timeout(CEILING, agy.read(&mut buf)).await.expect("fechamento a tempo") {
            Ok(0) | Err(_) => return received,
            Ok(n) => received.extend_from_slice(&buf[..n]),
        }
    }
}

#[tokio::test]
async fn speaker_frames_from_the_pilot_come_down_to_16_khz_across_split_reads() {
    let (mic, mut spoken) = speaker_server().await;
    let mut agy = open_speaker(&mic).await;
    let frames = &SPEAKER[GREETING_LEN..];
    let mut input = samples(&frames[5..5 + FIRST_FRAME]);
    input.extend(samples(&frames[5 + FIRST_FRAME + 5..]));
    assert_eq!(input.len(), 13_129, "os dois quadros da fixture");

    // Partido no meio de uma amostra, depois no meio do cabeçalho do segundo quadro; cada parte só
    // vai depois de o servidor ter lido a anterior.
    let mid_sample = 5 + 1001;
    agy.write_all(&frames[..mid_sample]).await.expect("parte 1");
    spoken.wait(330).await;
    let mid_header = 5 + FIRST_FRAME + 3;
    agy.write_all(&frames[mid_sample..mid_header]).await.expect("parte 2");
    spoken.wait(5_900).await;
    agy.write_all(&frames[mid_header..]).await.expect("parte 3");

    // A taxa cai a dois terços; a amostra 3k a 24 kHz cai no mesmo instante da 2k a 16 kHz.
    let out = spoken.wait(8_752).await;
    assert_eq!(out.len(), 8_752);
    for k in 0..out.len() / 2 {
        assert_eq!(out[2 * k], input[3 * k], "amostra {}", 2 * k);
    }
    mic.stop().await;
}

#[tokio::test]
async fn speech_in_frames_of_odd_size_keeps_the_ramp() {
    let (mic, mut spoken) = speaker_server().await;
    let mut agy = open_speaker(&mic).await;
    // Uma rampa de 300 por amostra a 24 kHz é a rampa de 450 por amostra a 16 kHz.
    let ramp: Vec<u8> = (0..61_i16).flat_map(|k| (300 * k).to_le_bytes()).collect();
    let mut stream = Vec::new();
    let mut rest = ramp.as_slice();
    for size in [7_usize, 13, 1, 101] {
        let (payload, tail) = rest.split_at(size);
        stream.push(b'A');
        stream.extend_from_slice(&u32::try_from(size).unwrap().to_le_bytes());
        stream.extend_from_slice(payload);
        rest = tail;
    }
    assert!(rest.is_empty());
    agy.write_all(&stream).await.expect("quadros");

    let out = spoken.wait(40).await;
    let expected: Vec<i16> = (0..40_i16).map(|j| 450 * j).collect();
    assert_eq!(out, expected);
    mic.stop().await;
}

#[tokio::test]
async fn a_different_greeting_is_refused() {
    let (mic, _spoken) = speaker_server().await;
    let long = [b'x'; 200];
    let refused: [&[u8]; 4] = [
        b"JETSKI-AUDIO/1 speaker rate=16000\n",
        b"JETSKI-AUDIO/2 speaker rate=24000\n",
        b"JETSKI-AUDIO/1 microphone rate=24000\n",
        &long,
    ];
    for greeting in refused {
        let mut agy = TcpStream::connect(mic.addr()).await.expect("conexão");
        agy.write_all(greeting).await.expect("saudação");
        assert_eq!(until_closed(&mut agy).await, b"", "{:?}", String::from_utf8_lossy(greeting));
    }
    // A saudação certa continua aceita depois das recusas.
    open_speaker(&mic).await;
    mic.stop().await;
}

/// O compasso de uma conexão de microfone no teste.
struct Beat {
    periods: mpsc::UnboundedSender<u32>,
    sent: usize,
    /// Quantas vezes o servidor pediu o próximo tique: o pedido n + 1 vem depois de ele tratar o n.
    asked: watch::Receiver<usize>,
}

/// O relógio do teste: cada `tick` passa períodos de 20 ms no microfone mais recente.
#[derive(Clone)]
struct Metronome {
    beats: Arc<Mutex<Vec<Beat>>>,
    created: Arc<watch::Sender<usize>>,
}

impl Metronome {
    fn new() -> Self {
        Self { beats: Arc::default(), created: Arc::new(watch::channel(0).0) }
    }

    fn clock(&self) -> MicClock {
        let metronome = self.clone();
        Arc::new(move || {
            let (periods, receiver) = mpsc::unbounded_channel();
            let (asking, asked) = watch::channel(0);
            metronome.beats.lock().unwrap().push(Beat { periods, sent: 0, asked });
            metronome.created.send_modify(|n| *n += 1);
            futures_util::stream::unfold((receiver, asking), |(mut receiver, asking)| async move {
                asking.send_modify(|n| *n += 1);
                receiver.recv().await.map(|periods| (periods, (receiver, asking)))
            })
            .boxed()
        })
    }

    async fn wait_microphone(&self, n: usize) {
        let mut created = self.created.subscribe();
        tokio::time::timeout(CEILING, created.wait_for(|count| *count >= n)).await.expect("microfone a tempo").expect("relógio vivo");
    }

    /// `periods` períodos passam de uma vez; volta quando o servidor terminou de tratá-los.
    async fn tick(&self, periods: u32) {
        let (mut asked, sent) = {
            let mut beats = self.beats.lock().unwrap();
            let beat = beats.last_mut().expect("compasso de um microfone");
            beat.periods.send(periods).expect("microfone vivo");
            beat.sent += 1;
            (beat.asked.clone(), beat.sent)
        };
        tokio::time::timeout(CEILING, asked.wait_for(|n| *n > sent)).await.expect("tique tratado a tempo").expect("microfone vivo");
    }
}

async fn read_bytes(agy: &mut TcpStream, n: usize) -> Vec<u8> {
    let mut bytes = vec![0; n];
    tokio::time::timeout(CEILING, agy.read_exact(&mut bytes)).await.expect("microfone a tempo").expect("microfone aberto");
    bytes
}

#[tokio::test]
async fn the_microphone_sends_whatsapp_audio_at_once_and_silence_in_real_time() {
    let metronome = Metronome::new();
    let (sink, _spoken) = recorder();
    let mic = AgyMic::bind(sink, MicOptions { clock: metronome.clock(), pause: at_once() }).await.expect("servidor");
    let mut agy = TcpStream::connect(mic.addr()).await.expect("conexão");
    metronome.wait_microphone(1).await;
    let frame = samples(WHATSAPP_FRAME);

    mic.hear(frame.clone());
    assert_eq!(read_bytes(&mut agy, WHATSAPP_FRAME.len()).await, WHATSAPP_FRAME, "o quadro sai sem esperar o relógio");
    // Os 60 ms do quadro passam: nada falta. Mais 40 ms sem áudio: 640 amostras de silêncio.
    metronome.tick(3).await;
    metronome.tick(2).await;
    mic.hear(frame);
    assert_eq!(read_bytes(&mut agy, 1280).await, vec![0; 1280], "o silêncio dos 40 ms");
    assert_eq!(read_bytes(&mut agy, WHATSAPP_FRAME.len()).await, WHATSAPP_FRAME, "o quadro seguinte");
    mic.stop().await;
}
