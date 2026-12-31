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
use hangar_agy_mic::{AgyMic, Links, MicClock, MicOptions, Pause, Speech, SpeechSink};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};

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
    let sink: SpeechSink = Arc::new(move |speech: Speech<'_>| {
        let mut kept = kept.lock().unwrap();
        match speech {
            Speech::Pcm(pcm) => kept.extend_from_slice(pcm),
            Speech::Cleared => kept.clear(),
        }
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
    let mic = AgyMic::bind(sink, MicOptions { clock: no_ticks(), pause: never(), ..MicOptions::default() }).await.expect("servidor");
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

    // A taxa cai a dois terços: de cada três amostras inteiras saem duas.
    let split = spoken.wait(8_752).await;
    assert_eq!(split.len(), 8_752);

    // O mesmo fluxo de uma vez só dá a mesma fala: partir não perde nem desloca amostra.
    let (whole_mic, mut whole_spoken) = speaker_server().await;
    let mut whole_agy = open_speaker(&whole_mic).await;
    whole_agy.write_all(frames).await.expect("fluxo inteiro");
    assert_eq!(whole_spoken.wait(8_752).await, split);
    mic.stop().await;
    whole_mic.stop().await;
}

/// Quadros `'A'` com `payload` partido nos tamanhos dados, o último com o resto.
fn speaker_frames(payload: &[u8], sizes: &[usize]) -> Vec<u8> {
    let mut stream = Vec::new();
    let mut rest = payload;
    for (index, size) in sizes.iter().enumerate() {
        let size = if index + 1 == sizes.len() { rest.len() } else { *size };
        let (frame, tail) = rest.split_at(size);
        stream.push(b'A');
        stream.extend_from_slice(&u32::try_from(size).unwrap().to_le_bytes());
        stream.extend_from_slice(frame);
        rest = tail;
    }
    stream
}

#[tokio::test]
async fn speech_in_frames_of_odd_size_keeps_the_ramp() {
    let (mic, mut spoken) = speaker_server().await;
    let mut agy = open_speaker(&mic).await;
    // Uma rampa de 100 por amostra a 24 kHz é a rampa de 150 por amostra a 16 kHz.
    let ramp: Vec<u8> = (0..241_i16).flat_map(|k| (100 * k).to_le_bytes()).collect();
    agy.write_all(&speaker_frames(&ramp, &[7, 13, 1, 0])).await.expect("quadros");

    let out = spoken.wait(160).await;
    assert_eq!(out.len(), 160, "241 amostras inteiras são 80 trios, 160 amostras");
    // Passado o começo do filtro, a rampa segue com o mesmo passo e um atraso fixo de no máximo 2 ms.
    let steady = &out[60..];
    let delay = 60 - (f64::from(steady[0]) / 150.0).round() as i32;
    assert!((0..=32).contains(&delay), "atraso de {delay} amostras");
    for (k, sample) in steady.iter().enumerate() {
        let expected = 150 * (60 + k as i32 - delay);
        assert!((i32::from(*sample) - expected).abs() <= 1, "amostra {}: {sample} contra {expected}", 60 + k);
    }
    mic.stop().await;
}

/// Um tom a 24 kHz pelo alto-falante; volta a força dele a 16 kHz, passado o começo do filtro.
async fn speaker_tone_rms(hz: f64) -> f64 {
    let (mic, mut spoken) = speaker_server().await;
    let mut agy = open_speaker(&mic).await;
    let tone: Vec<u8> = (0..4_800)
        .flat_map(|n| ((10_000.0 * (std::f64::consts::TAU * hz * f64::from(n) / 24_000.0).sin()).round() as i16).to_le_bytes())
        .collect();
    agy.write_all(&speaker_frames(&tone, &[0])).await.expect("tom");
    let out = spoken.wait(3_200).await;
    mic.stop().await;
    let steady = &out[200..];
    (steady.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>() / steady.len() as f64).sqrt()
}

#[tokio::test]
async fn speech_above_8_khz_does_not_fold_into_the_16_khz_line() {
    // Um seno de amplitude 10 000 tem força 7 071.
    let voice = speaker_tone_rms(1_000.0).await;
    assert!((6_500.0..7_600.0).contains(&voice), "a voz a 1 kHz passa: {voice}");
    // 10 kHz não cabe a 16 kHz; sem filtro, voltaria como 6 kHz com a força inteira.
    let folded = speaker_tone_rms(10_000.0).await;
    assert!(folded < 350.0, "10 kHz rebatido com força {folded}");
}

/// A interrupção chega entre dois quadros, no mesmo envio: só a fala de depois dela sobra, do começo.
#[tokio::test]
async fn an_interruption_drops_the_speech_that_came_before_it() {
    let payload: Vec<u8> = [900_i16; 1_200].iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let after = speaker_frames(&payload, &[payload.len()]);
    let (mic, mut spoken) = speaker_server().await;
    let mut agy = open_speaker(&mic).await;
    let mut stream = speaker_frames(&[7; 6_000], &[6_000]);
    stream.extend([b'C', 0, 0, 0, 0]);
    stream.extend(&after);
    agy.write_all(&stream).await.expect("fala, interrupção e fala");
    let kept = tokio::time::timeout(CEILING, async {
        loop {
            spoken.count.changed().await.expect("servidor vivo");
            let kept = spoken.samples.lock().unwrap().clone();
            if kept.len() == 800 { break kept; }
        }
    }).await.expect("a fala de depois a tempo");

    let (alone, mut expected) = speaker_server().await;
    let mut agy = open_speaker(&alone).await;
    agy.write_all(&after).await.expect("só a fala de depois");
    assert_eq!(kept, expected.wait(800).await, "o filtro também recomeça");
    mic.stop().await;
    alone.stop().await;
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
    let mic = AgyMic::bind(sink, MicOptions { clock: metronome.clock(), pause: at_once(), ..MicOptions::default() }).await.expect("servidor");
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

/// Um microfone só de quadros do WhatsApp: o relógio do teste e toda conexão calada já é microfone.
async fn microphone_server() -> (AgyMic, Metronome) {
    let metronome = Metronome::new();
    let (sink, _spoken) = recorder();
    let mic = AgyMic::bind(sink, MicOptions { clock: metronome.clock(), pause: at_once(), ..MicOptions::default() }).await.expect("servidor");
    (mic, metronome)
}

async fn hear_three_frames(mic: &AgyMic, agy: &mut TcpStream) {
    for _ in 0..3 {
        mic.hear(samples(WHATSAPP_FRAME));
        assert_eq!(read_bytes(agy, WHATSAPP_FRAME.len()).await, WHATSAPP_FRAME);
    }
}

#[tokio::test]
async fn a_new_microphone_connection_takes_the_whatsapp_audio() {
    let (mic, metronome) = microphone_server().await;
    let mut old = TcpStream::connect(mic.addr()).await.expect("primeira conexão");
    metronome.wait_microphone(1).await;
    let mut new = TcpStream::connect(mic.addr()).await.expect("segunda conexão");
    metronome.wait_microphone(2).await;

    mic.hear(samples(WHATSAPP_FRAME));
    assert_eq!(read_bytes(&mut new, WHATSAPP_FRAME.len()).await, WHATSAPP_FRAME, "o áudio vai à conexão nova");
    mic.stop().await;
    assert_eq!(until_closed(&mut old).await, b"", "a antiga não recebeu o áudio");
}

#[tokio::test]
async fn audio_sent_ahead_of_the_clock_defers_silence_by_at_most_120_ms() {
    let (mic, metronome) = microphone_server().await;
    let mut agy = TcpStream::connect(mic.addr()).await.expect("conexão");
    metronome.wait_microphone(1).await;
    // 180 ms de áudio de uma vez; o relógio anda os mesmos 180 ms. Só 120 ms contam à frente: faltam 60 ms
    // de silêncio, 960 amostras.
    hear_three_frames(&mic, &mut agy).await;
    metronome.tick(9).await;
    mic.hear(samples(WHATSAPP_FRAME));
    assert_eq!(read_bytes(&mut agy, 1_920).await, vec![0; 1_920], "o silêncio dos 60 ms além do teto");
    assert_eq!(read_bytes(&mut agy, WHATSAPP_FRAME.len()).await, WHATSAPP_FRAME, "o quadro seguinte");
    mic.stop().await;
}

#[tokio::test]
async fn a_late_tick_sends_at_most_one_second_of_silence() {
    let (mic, metronome) = microphone_server().await;
    let mut agy = TcpStream::connect(mic.addr()).await.expect("conexão");
    metronome.wait_microphone(1).await;
    // O agy travou 2 s: sai 1 s de silêncio, 16 000 amostras, e logo o áudio.
    metronome.tick(100).await;
    mic.hear(samples(WHATSAPP_FRAME));
    assert_eq!(read_bytes(&mut agy, 32_000).await, vec![0; 32_000], "1 s de silêncio");
    assert_eq!(read_bytes(&mut agy, WHATSAPP_FRAME.len()).await, WHATSAPP_FRAME, "o quadro logo depois");
    mic.stop().await;
}

/// Uma espera que só acaba quando o teste solta; cada pedido chega com a duração.
fn held_pause() -> (Pause, mpsc::UnboundedReceiver<(Duration, oneshot::Sender<()>)>) {
    let (requests, received) = mpsc::unbounded_channel();
    let pause: Pause = Arc::new(move |duration| {
        let (release, released) = oneshot::channel();
        let _ = requests.send((duration, release));
        Box::pin(async move {
            let _ = released.await;
        })
    });
    (pause, received)
}

#[tokio::test]
async fn a_connection_silent_for_700_ms_is_the_microphone() {
    let metronome = Metronome::new();
    let (pause, mut pauses) = held_pause();
    let (sink, _spoken) = recorder();
    let mic = AgyMic::bind(sink, MicOptions { clock: metronome.clock(), pause, ..MicOptions::default() }).await.expect("servidor");
    let _agy = TcpStream::connect(mic.addr()).await.expect("conexão");
    let (duration, release) = tokio::time::timeout(CEILING, pauses.recv()).await.expect("espera pedida a tempo").expect("servidor vivo");
    assert_eq!(duration, Duration::from_millis(700));
    assert_eq!(*metronome.created.borrow(), 0, "antes da espera acabar, ainda não é microfone");
    release.send(()).expect("conexão esperando");
    metronome.wait_microphone(1).await;
    mic.stop().await;
}

#[tokio::test]
async fn a_speaker_that_greets_after_the_wait_still_speaks_and_hands_the_microphone_back() {
    let metronome = Metronome::new();
    let (sink, mut spoken) = recorder();
    let mic = AgyMic::bind(sink, MicOptions { clock: metronome.clock(), pause: at_once(), ..MicOptions::default() }).await.expect("servidor");
    let mut microphone = TcpStream::connect(mic.addr()).await.expect("microfone");
    metronome.wait_microphone(1).await;
    // A espera já passou quando o alto-falante saúda: ele tomou a vez de microfone.
    let mut late = TcpStream::connect(mic.addr()).await.expect("alto-falante");
    metronome.wait_microphone(2).await;
    late.write_all(&SPEAKER[..GREETING_LEN]).await.expect("saudação");
    let mut ok = vec![0; OK.len()];
    tokio::time::timeout(CEILING, late.read_exact(&mut ok)).await.expect("OK a tempo").expect("OK");
    assert_eq!(ok, OK, "a saudação atrasada é atendida");

    late.write_all(&speaker_frames(&SPEAKER[GREETING_LEN + 5..GREETING_LEN + 5 + 300], &[0])).await.expect("fala");
    assert_eq!(spoken.wait(100).await.len(), 100, "a fala chega ao motor");
    mic.hear(samples(WHATSAPP_FRAME));
    assert_eq!(read_bytes(&mut microphone, WHATSAPP_FRAME.len()).await, WHATSAPP_FRAME, "o microfone de antes voltou à vez");
    mic.stop().await;
}

async fn links_become(links: &mut watch::Receiver<Links>, expected: Links) {
    tokio::time::timeout(CEILING, links.wait_for(|now| *now == expected)).await.expect("estado a tempo").expect("servidor vivo");
}

#[tokio::test]
async fn links_show_when_the_agy_microphone_and_speaker_are_open() {
    let metronome = Metronome::new();
    let (pause, mut pauses) = held_pause();
    let (sink, _spoken) = recorder();
    let mic = AgyMic::bind(sink, MicOptions { clock: metronome.clock(), pause, ..MicOptions::default() }).await.expect("servidor");
    let mut links = mic.links();
    assert_eq!(*links.borrow(), Links::default(), "nada ligado antes do agy");

    let microphone = TcpStream::connect(mic.addr()).await.expect("microfone");
    let (_, release) = tokio::time::timeout(CEILING, pauses.recv()).await.expect("espera a tempo").expect("servidor vivo");
    release.send(()).expect("conexão esperando");
    links_become(&mut links, Links { microphone: true, speaker: false }).await;
    let speaker = open_speaker(&mic).await;
    links_become(&mut links, Links { microphone: true, speaker: true }).await;
    drop(speaker);
    links_become(&mut links, Links { microphone: true, speaker: false }).await;
    drop(microphone);
    links_become(&mut links, Links::default()).await;
    mic.stop().await;
}
