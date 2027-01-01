//! O par WebRTC com o realtime da OpenAI: o app-server só troca o SDP; o áudio vai direto daqui para a OpenAI. Na voz do
//! Google o servidor é o outro lado: responde a oferta do aparelho.
use crate::{FRAME, RATE, stun::public_address};
use std::{net::{IpAddr, SocketAddr, UdpSocket}, sync::{Arc, Once, atomic::{AtomicBool, Ordering}}, thread::JoinHandle, time::{Duration, Instant}};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
    change::{SdpAnswer, SdpOffer, SdpPendingOffer}, format::Codec, media::{Direction, Frequency, MediaKind, MediaTime, Mid}, net::{Protocol, Receive}};

// UDP bloqueado não dá erro: só nunca conecta. Sem prazo a tela fica em "conectando" para sempre.
const CONNECT_DEADLINE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtcError { Network, Answer, Media, Microphone, Speaker, Reconnect }

pub enum RtcEvent { Connected, Closed, Levels(f32, f32), Failed(RtcError) }

pub struct Offer { pub sdp: String, rtc: Rtc, socket: UdpSocket, local: Local, mid: Mid, pending: SdpPendingOffer }

/// A resposta à oferta de um aparelho, com o par pronto para [`run_answer`].
pub struct Answer { pub sdp: String, link: Link }

/// O par negociado, dos dois lados.
struct Link { rtc: Rtc, socket: UdpSocket, local: Local,
    /// Quem responde só a conhece pelo primeiro evento de mídia.
    mid: Option<Mid> }

/// O endereço nosso que recebeu cada pacote: o socket escuta em 0.0.0.0 e não diz qual foi, e o str0m precisa dele para
/// achar o candidato.
enum Local { One(SocketAddr), Routed { port: u16, known: Vec<(IpAddr, SocketAddr)> } }

impl Local {
    fn toward(&mut self, source: SocketAddr) -> SocketAddr {
        let (port, known) = match self { Self::One(local) => return *local, Self::Routed { port, known } => (*port, known) };
        if let Some((_, local)) = known.iter().find(|(ip, _)| *ip == source.ip()) { return *local; }
        let local = SocketAddr::new(local_ip_to(source.ip()).unwrap_or(IpAddr::from([0, 0, 0, 0])), port);
        known.push((source.ip(), local));
        local
    }
}

/// O som de uma ponta do par: microfone e alto-falante do aparelho, ou o PCM da ligação no servidor. Criado na thread do
/// par, depois de aceita a resposta; mono, em quadros de 20 ms para o Opus.
pub trait Port {
    /// A taxa desta ponta (8, 12, 16, 24 ou 48 kHz). O Opus codifica e decodifica direto nela, com o filtro dele:
    /// reamostrar depois rebateria o que passa da metade da taxa.
    fn rate(&self) -> u32 { RATE }
    /// O próximo quadro de [`FRAME`] amostras a [`RATE`] para a OpenAI, quando já há um inteiro: a ponta a 48 kHz.
    fn next_frame(&mut self) -> Option<[f32; FRAME]> { None }
    /// O próximo quadro de 20 ms na taxa da ponta, em `frame`; falso enquanto não há um inteiro.
    fn fill_frame(&mut self, frame: &mut [f32]) -> bool {
        self.next_frame().is_some_and(|next| { frame.copy_from_slice(&next); true })
    }
    /// O que a OpenAI falou, já decodificado na taxa da ponta.
    fn play(&mut self, samples: &[f32]);
    /// Uma volta do laço com a chamada conectada, antes de ler os quadros.
    fn refill(&mut self) {}
    /// A mídia conectou: o que se juntou antes é velho.
    fn connected(&mut self) {}
    fn failed(&self) -> Option<RtcError> { None }
    /// A ponta acabou (a ligação desligou): o par fecha sem erro.
    fn closed(&self) -> bool { false }
    /// Pedido de oferta nova; ler o pedido o consome.
    fn take_reconnect(&mut self) -> bool { false }
    /// (entrada, saída) para a tela.
    fn levels(&self) -> (f32, f32) { (0.0, 0.0) }
    /// Campos próprios da ponta na linha de 5 s do diário, já com o espaço na frente.
    fn summary(&mut self) -> String { String::new() }
    /// O par vai fechar: o que ainda não tocou pode ficar para a próxima conexão.
    fn keep_unplayed(&mut self) {}
}

static CRYPTO: Once = Once::new();

/// O IP que sai para a internet; o socket escuta em 0.0.0.0, mas o candidato precisa do endereço real.
pub fn route_ip() -> Option<IpAddr> { local_ip_to(IpAddr::from([8, 8, 8, 8])) }

/// O IP desta máquina na rota até `peer`: na VPN e na rede local ele não é o da internet. Nada é enviado.
pub fn local_ip_to(peer: IpAddr) -> Option<IpAddr> {
    let probe = UdpSocket::bind("0.0.0.0:0").ok()?;
    probe.connect((peer, 80)).ok()?;
    Some(probe.local_addr().ok()?.ip())
}

/// Os IPv4 dos candidatos da oferta. Nome `.local` e IPv6 ficam fora: o socket é IPv4.
pub fn offered_ips(sdp: &str) -> Vec<IpAddr> {
    let mut ips: Vec<IpAddr> = sdp.lines().filter_map(|line| line.trim().strip_prefix("a=candidate:"))
        .filter_map(|candidate| candidate.split_whitespace().nth(4)?.parse().ok()).filter(IpAddr::is_ipv4).collect();
    ips.sort_unstable();
    ips.dedup();
    ips
}

pub fn offer() -> Result<Offer, RtcError> { offer_on(route_ip().ok_or(RtcError::Network)?) }

/// A oferta para o servidor do Hangar em `server`, que pode estar na mesma rede, na VPN ou em outra: leva os endereços desta
/// máquina até ele e na internet.
pub fn offer_to(server: Option<IpAddr>) -> Result<Offer, RtcError> {
    let route = route_ip().ok_or(RtcError::Network)?;
    let near = server.and_then(local_ip_to).filter(|ip| *ip != route && !ip.is_loopback());
    offer_with(route, near, public_address)
}

/// A oferta com o candidato em `ip`.
pub fn offer_on(ip: IpAddr) -> Result<Offer, RtcError> { offer_with(ip, None, |_| None) }

fn offer_with(ip: IpAddr, near: Option<IpAddr>, public: impl FnOnce(&UdpSocket) -> Option<SocketAddr>) -> Result<Offer, RtcError> {
    CRYPTO.call_once(|| str0m::crypto::from_feature_flags().install_process_default());
    let mut rtc = RtcConfig::new().build(Instant::now());
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|_| RtcError::Network)?;
    let local = SocketAddr::new(ip, socket.local_addr().map_err(|_| RtcError::Network)?.port());
    rtc.add_local_candidate(Candidate::host(local, "udp").map_err(|_| RtcError::Network)?).ok_or(RtcError::Network)?;
    let received = if near.is_some() { Local::Routed { port: local.port(), known: Vec::new() } } else { Local::One(local) };
    if let Some(near) = near { rtc.add_local_candidate(Candidate::host(SocketAddr::new(near, local.port()), "udp").map_err(|_| RtcError::Network)?); }
    add_public(&mut rtc, public(&socket), local);
    let mut api = rtc.sdp_api();
    let mid = api.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
    // O nome é o que o Realtime espera; sem o canal a OpenAI não abre a sessão.
    api.add_channel("oai-events".into());
    let (offer, pending) = api.apply().ok_or(RtcError::Media)?;
    Ok(Offer { sdp: offer.to_sdp_string(), rtc, socket, local: received, mid, pending })
}

/// O endereço de fora sai pelo mesmo socket de `base`.
fn add_public(rtc: &mut Rtc, address: Option<SocketAddr>, base: SocketAddr) {
    if let Some(candidate) = address.and_then(|address| Candidate::server_reflexive(address, base, "udp").ok()) { rtc.add_local_candidate(candidate); }
}

/// A oferta ou a resposta leva o endereço de quem a mandou na internet.
pub fn has_public_address(sdp: &str) -> bool { sdp.lines().any(|line| line.starts_with("a=candidate:") && line.contains(" typ srflx")) }

/// Responde a oferta de um aparelho com um candidato em cada um de `ips`, os endereços desta máquina que ele pode alcançar.
/// O aparelho que mandou o endereço dele na internet recebe também o desta máquina.
pub fn answer(offer: &str, ips: &[IpAddr]) -> Result<Answer, RtcError> { answer_with(offer, ips, route_ip(), public_address) }

/// `route`: o endereço desta máquina na saída para a internet.
fn answer_with(offer: &str, ips: &[IpAddr], route: Option<IpAddr>, public: impl FnOnce(&UdpSocket) -> Option<SocketAddr>) -> Result<Answer, RtcError> {
    let anywhere = has_public_address(offer);
    CRYPTO.call_once(|| str0m::crypto::from_feature_flags().install_process_default());
    let offer = SdpOffer::from_sdp_string(offer).map_err(|_| RtcError::Answer)?;
    let mut rtc = RtcConfig::new().build(Instant::now());
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|_| RtcError::Network)?;
    let port = socket.local_addr().map_err(|_| RtcError::Network)?.port();
    let mut added = 0;
    for ip in ips {
        let Ok(candidate) = Candidate::host(SocketAddr::new(*ip, port), "udp") else { continue };
        if rtc.add_local_candidate(candidate).is_some() { added += 1; }
    }
    if added == 0 { return Err(RtcError::Network); }
    if let Some(ip) = route.filter(|ip| anywhere && ips.contains(ip)) { add_public(&mut rtc, public(&socket), SocketAddr::new(ip, port)); }
    let answer = rtc.sdp_api().accept_offer(offer).map_err(|_| RtcError::Answer)?;
    Ok(Answer { sdp: answer.to_sdp_string(), link: Link { rtc, socket, local: Local::Routed { port, known: Vec::new() }, mid: None } })
}

/// Liga o par numa thread própria. `open` abre o som dentro dela (o fluxo do cpal fica na thread que o usa) e `log` é o
/// diário de quem chama, que nunca recebe fala nem texto.
// O canal de eventos precisa ser ilimitado: com send_blocking num canal cheio o laço de mídia travaria.
pub fn run<P: Port>(offer: Offer, answer: String, open: impl FnOnce() -> Result<P, RtcError> + Send + 'static,
    events: async_channel::Sender<RtcEvent>, stop: Arc<AtomicBool>, log: fn(&str)) -> JoinHandle<()> {
    spawn_link(move || accepted(offer, &answer, log), open, events, stop, log)
}

/// Como o [`run`], do lado que respondeu a oferta.
pub fn run_answer<P: Port>(answer: Answer, open: impl FnOnce() -> Result<P, RtcError> + Send + 'static,
    events: async_channel::Sender<RtcEvent>, stop: Arc<AtomicBool>, log: fn(&str)) -> JoinHandle<()> {
    spawn_link(move || Ok(answer.link), open, events, stop, log)
}

fn spawn_link<P: Port>(link: impl FnOnce() -> Result<Link, RtcError> + Send + 'static, open: impl FnOnce() -> Result<P, RtcError> + Send + 'static,
    events: async_channel::Sender<RtcEvent>, stop: Arc<AtomicBool>, log: fn(&str)) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let outcome = link().and_then(|link| drive(link, open, &events, &stop, log));
        log(&format!("rtc thread end outcome={outcome:?}"));
        let _ = events.send_blocking(match outcome { Ok(()) => RtcEvent::Closed, Err(error) => RtcEvent::Failed(error) });
    })
}

/// O par da nossa oferta com a resposta do outro lado.
fn accepted(offer: Offer, answer: &str, log: fn(&str)) -> Result<Link, RtcError> {
    let Offer { mut rtc, socket, local, mid, pending, .. } = offer;
    let answer = SdpAnswer::from_sdp_string(answer).map_err(|_| RtcError::Answer)?;
    rtc.sdp_api().accept_answer(pending, answer).map_err(|_| RtcError::Answer)?;
    log("rtc answer accepted");
    Ok(Link { rtc, socket, local, mid: Some(mid) })
}

/// Contadores da janela de 5 s do diário: dizem se o microfone sai e se o áudio da OpenAI chega.
#[derive(Default)]
struct Window { written: u32, write_errors: u32, encode_errors: u32, no_writer: u32, no_opus: u32,
    received: u32, decode_errors: u32, max_in: f32, max_out: f32,
    // RTP que chegou ao socket antes do str0m: separa "a OpenAI não mandou" de "o str0m descartou".
    rtp_raw: u32,
    // Maior intervalo entre pacotes (ms) no socket e na entrega do str0m: rajada da rede ou do laço.
    gap_raw_ms: u32, gap_media_ms: u32,
    // Volta mais longa do laço (ms): se bate com o intervalo no socket, quem segura é o app.
    loop_max_ms: u32,
    // Pela numeração e pelo relógio do RTP, o que o intervalo bruto mistura: pacotes que faltaram (perda na rede),
    // atraso da chegada além do tempo de áudio (oscilação da rede) e áudio que o servidor nem mandou (silêncio).
    lost: u32, late_max_ms: u32, skipped_max_ms: u32 }

/// Chegada de cada pacote comparada ao anterior: numeração, relógio do áudio e relógio da parede.
#[derive(Default)]
struct Arrival { last: Option<(u64, u64, Instant)> }

impl Arrival {
    /// `seq`: primeiro e último número do pacote; `media_us`: relógio do áudio dele.
    fn observe(&mut self, seq: (u64, u64), media_us: u64, now: Instant, window: &mut Window) {
        if let Some((prev_seq, prev_us, prev_at)) = self.last {
            window.lost += seq.0.saturating_sub(prev_seq + 1) as u32;
            let audio_ms = media_us.saturating_sub(prev_us) / 1000;
            let wall_ms = now.duration_since(prev_at).as_millis() as u64;
            window.late_max_ms = window.late_max_ms.max(wall_ms.saturating_sub(audio_ms) as u32);
            // Pacote seguido na numeração com salto no relógio: o servidor pulou áudio (silêncio), não a rede.
            if seq.0 == prev_seq + 1 { window.skipped_max_ms = window.skipped_max_ms.max(audio_ms.saturating_sub(20) as u32); }
        }
        // Pacote atrasado que chega depois de um mais novo não volta o relógio.
        if self.last.is_none_or(|(prev, ..)| seq.1 > prev) { self.last = Some((seq.1, media_us, now)); }
    }
}

/// RTP (não RTCP) pelo cabeçalho, que o SRTP deixa em claro.
fn is_rtp(datagram: &[u8]) -> bool {
    datagram.len() >= 12 && (128..=191).contains(&datagram[0]) && !(192..=223).contains(&datagram[1])
}

fn rtp_seq(datagram: &[u8]) -> u16 { u16::from_be_bytes([datagram[2], datagram[3]]) }

/// A OpenAI manda um pacote solto e reinicia o fluxo com o mesmo SSRC e sequência menor; o str0m
/// toma o solto como referência e descarta o resto como duplicado. Só libera após dois em sequência.
#[derive(Default)]
struct RtpStart { open: bool, held: Option<(u16, Vec<u8>, SocketAddr)> }

enum Admit { Pass, Hold, Release(Vec<u8>, SocketAddr) }

impl RtpStart {
    fn admit(&mut self, seq: u16, datagram: &[u8], source: SocketAddr) -> Admit {
        if self.open { return Admit::Pass; }
        match self.held.take() {
            Some((prev, bytes, from)) if seq == prev.wrapping_add(1) => { self.open = true; Admit::Release(bytes, from) }
            _ => { self.held = Some((seq, datagram.to_vec(), source)); Admit::Hold }
        }
    }
}

const SUMMARY_EVERY: Duration = Duration::from_secs(5);
const WRITE_DEADLINE: Duration = Duration::from_secs(5);

/// O codificador e o decodificador Opus na taxa da ponta.
pub(crate) fn codec(rate: u32) -> Result<(opus_rs::OpusEncoder, opus_rs::OpusDecoder), RtcError> {
    let rate = i32::try_from(rate).map_err(|_| RtcError::Media)?;
    let encoder = opus_rs::OpusEncoder::new(rate, 1, opus_rs::Application::Voip).map_err(|_| RtcError::Media)?;
    let decoder = opus_rs::OpusDecoder::new(rate, 1).map_err(|_| RtcError::Media)?;
    Ok((encoder, decoder))
}

/// Só o campo `type` dos eventos do canal; o resto pode trazer fala transcrita.
fn event_type(data: &[u8]) -> String {
    serde_json::from_slice::<serde_json::Value>(data).ok()
        .and_then(|v| v["type"].as_str().map(str::to_owned)).unwrap_or_else(|| "?".into())
}

fn drive<P: Port>(link: Link, open: impl FnOnce() -> Result<P, RtcError>, events: &async_channel::Sender<RtcEvent>,
    stop: &AtomicBool, log: fn(&str)) -> Result<(), RtcError> {
    let Link { mut rtc, socket, mut local, mut mid } = link;
    // Abrir o som aqui: o fluxo do cpal fica na thread que o usa, e a tela não espera o WASAPI.
    let mut audio = open()?;
    let (mut window, mut last_summary) = (Window::default(), Instant::now());
    let (mut last_type, mut repeats, mut usage_logged) = (String::new(), 0u32, 0u32);
    let (mut heard_user, mut delegated) = (false, false);
    let (mut encoder, mut decoder) = codec(audio.rate())?;
    let mut frame = vec![0f32; audio.rate() as usize / 50];
    let (mut connected, mut timestamp, mut buffer) = (false, 0u64, vec![0u8; 2000]);
    let mut rtp_start = RtpStart::default();
    let (mut last_raw, mut last_media): (Option<Instant>, Option<Instant>) = (None, None);
    let mut arrival = Arrival::default();
    let (mut write_errors, mut last_written) = (0u32, Instant::now());
    let (mut decoded, mut packet) = (vec![0f32; FRAME * 2], vec![0u8; 1500]);
    let (started, mut last_levels) = (Instant::now(), Instant::now());
    let mut loop_top = Instant::now();
    let result = loop {
        let now = Instant::now();
        window.loop_max_ms = window.loop_max_ms.max(now.duration_since(loop_top).as_millis() as u32);
        loop_top = now;
        if stop.load(Ordering::Relaxed) || audio.closed() { break Ok(()); }
        if audio.take_reconnect() { log("rtc reconnect requested"); break Err(RtcError::Reconnect); }
        // Ninguém ouve mais: sem isto o microfone ficaria aberto.
        if events.is_closed() { break Err(RtcError::Network); }
        if !connected && started.elapsed() > CONNECT_DEADLINE { break Err(RtcError::Network); }
        if let Some(error) = audio.failed() { break Err(error); }
        let (input, output) = audio.levels();
        (window.max_in, window.max_out) = (window.max_in.max(input), window.max_out.max(output));
        if last_summary.elapsed() >= SUMMARY_EVERY {
            let w = std::mem::take(&mut window);
            log(&format!("rtc summary connected={connected} written={} write_errors={} encode_errors={} no_writer={} no_opus={} received={} rtp_raw={} decode_errors={} max_in={:.4} max_out={:.4} gap_raw_ms={} gap_media_ms={} loop_max_ms={} lost={} late_max_ms={} skipped_max_ms={}{}",
                w.written, w.write_errors, w.encode_errors, w.no_writer, w.no_opus, w.received, w.rtp_raw, w.decode_errors,
                w.max_in, w.max_out, w.gap_raw_ms, w.gap_media_ms, w.loop_max_ms, w.lost, w.late_max_ms, w.skipped_max_ms, audio.summary()));
            last_summary = Instant::now();
        }
        let timeout = match rtc.poll_output() {
            Err(_) => break Err(RtcError::Network),
            Ok(Output::Transmit(t)) => { let _ = socket.send_to(&t.contents, t.destination); continue; }
            Ok(Output::Event(event)) => {
                match event {
                    Event::Connected => {
                        log("rtc connected");
                        connected = true;
                        last_written = Instant::now();
                        audio.connected();
                        let _ = events.send_blocking(RtcEvent::Connected);
                    }
                    Event::IceConnectionStateChange(state) => {
                        log(&format!("rtc ice {state:?}"));
                        if state == IceConnectionState::Disconnected { break Err(RtcError::Network); }
                    }
                    Event::MediaAdded(added) if added.kind == MediaKind::Audio && mid.is_none() => mid = Some(added.mid),
                    Event::ChannelOpen(id, label) => log(&format!("rtc channel open id={id:?} label={label}")),
                    Event::ChannelClose(id) => log(&format!("rtc channel close id={id:?}")),
                    Event::ChannelData(data) => {
                        // Deltas chegam aos montes: repetição do mesmo tipo vira uma contagem.
                        let kind = event_type(&data.data);
                        // Formato desconhecido: só os números e o caminho das chaves vão ao diário, nunca texto.
                        if kind == "session.usage.updated" && usage_logged < 3 {
                            usage_logged += 1;
                            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&data.data) {
                                let leaves: Vec<String> = numeric_leaves(&value).into_iter().map(|(path, n)| format!("{path}={n}")).collect();
                                log(&format!("rtc usage {}", leaves.join(" ")));
                            }
                        }
                        // Pedido de ação que a voz respondeu sozinha some sem rastro: o turno sem delegação fica no diário.
                        match kind.as_str() {
                            "input_transcript.added" => heard_user = true,
                            "delegation.created" => delegated = true,
                            "turn.done" => {
                                if heard_user && !delegated { log("realtime answered without delegation"); }
                                (heard_user, delegated) = (false, false);
                            }
                            _ => {}
                        }
                        if kind == last_type { repeats += 1; } else {
                            if repeats > 0 { log(&format!("rtc channel event type={last_type} repeated={repeats}")); }
                            log(&format!("rtc channel event type={kind} bytes={}", data.data.len()));
                            (last_type, repeats) = (kind, 0);
                        }
                    }
                    Event::MediaData(media) => {
                        window.received += 1;
                        let now = Instant::now();
                        if let Some(prev) = last_media { window.gap_media_ms = window.gap_media_ms.max(now.duration_since(prev).as_millis() as u32); }
                        last_media = Some(now);
                        arrival.observe((**media.seq_range.start(), **media.seq_range.end()), media.time.as_micros(), media.network_time, &mut window);
                        match decoder.decode(&media.data, FRAME, &mut decoded) {
                            Ok(n) => audio.play(&decoded[..n]),
                            Err(_) => window.decode_errors += 1,
                        }
                    }
                    _ => {}
                }
                continue;
            }
            Ok(Output::Timeout(t)) => t,
        };
        // Mídia escrita antes do Connected é descartada pelo str0m.
        if connected {
            audio.refill();
            let mut return_media_failure = false;
            while audio.fill_frame(&mut frame) {
                let Ok(len) = encoder.encode(&frame, frame.len(), &mut packet) else { window.encode_errors += 1; continue };
                let Some(mid) = mid else { window.no_writer += 1; break };
                let Some(writer) = rtc.writer(mid) else { window.no_writer += 1; break };
                let Some(pt) = writer.payload_params().find(|p| p.spec().codec == Codec::Opus).map(|p| p.pt()) else { window.no_opus += 1; break };
                // Falha persistente de escrita deixaria a chamada conectada com o microfone mudo para a OpenAI.
                match writer.write(pt, Instant::now(), MediaTime::new(timestamp, Frequency::FORTY_EIGHT_KHZ), packet[..len].to_vec()) {
                    Ok(_) => { write_errors = 0; window.written += 1; last_written = Instant::now(); }
                    Err(_) => { write_errors += 1; window.write_errors += 1; if write_errors >= 50 { return_media_failure = true; break; } }
                }
                // O relógio do RTP do Opus é sempre de 48 kHz, qualquer que seja a taxa da ponta.
                timestamp += FRAME as u64;
            }
            if return_media_failure { break Err(RtcError::Media); }
            // Mudo também escreve quadros (silêncio): sem escrita por 5 s o microfone, o codec ou o writer pararam.
            if last_written.elapsed() > WRITE_DEADLINE {
                log(&format!("rtc media stalled: no frame written for 5s encode_errors={} no_writer={} no_opus={}", window.encode_errors, window.no_writer, window.no_opus));
                break Err(RtcError::Media);
            }
            if last_levels.elapsed() >= Duration::from_millis(60) {
                let (input, output) = audio.levels();
                (window.max_in, window.max_out) = (window.max_in.max(input), window.max_out.max(output));
                let _ = events.try_send(RtcEvent::Levels(input, output));
                last_levels = Instant::now();
            }
        }
        // Relógio vencido não pode pular a leitura: enviando áudio a cada volta, o socket nunca era lido
        // e a voz da OpenAI se perdia no buffer. Acorda no mínimo a cada 10 ms para drenar o microfone.
        let now = Instant::now();
        if timeout <= now && rtc.handle_input(Input::Timeout(now)).is_err() { break Err(RtcError::Network); }
        let wait = timeout.saturating_duration_since(now).clamp(Duration::from_millis(1), Duration::from_millis(10));
        let _ = socket.set_read_timeout(Some(wait));
        match socket.recv_from(&mut buffer) {
            Ok((n, source)) => {
                if is_rtp(&buffer[..n]) {
                    window.rtp_raw += 1;
                    let now = Instant::now();
                    if let Some(prev) = last_raw { window.gap_raw_ms = window.gap_raw_ms.max(now.duration_since(prev).as_millis() as u32); }
                    last_raw = Some(now);
                    match rtp_start.admit(rtp_seq(&buffer[..n]), &buffer[..n], source) {
                        Admit::Hold => continue,
                        Admit::Pass => {}
                        Admit::Release(held, from) => {
                            log("rtc rtp stream open");
                            let Ok(contents) = held.as_slice().try_into() else { continue };
                            if rtc.handle_input(Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source: from, destination: local.toward(from), contents })).is_err() { break Err(RtcError::Network); }
                        }
                    }
                }
                let Ok(contents) = buffer[..n].try_into() else { continue };
                if rtc.handle_input(Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local.toward(source), contents })).is_err() { break Err(RtcError::Network); }
            }
            Err(_) => { if rtc.handle_input(Input::Timeout(Instant::now())).is_err() { break Err(RtcError::Network); } }
        }
    };
    audio.keep_unplayed();
    rtc.disconnect();
    result
}

/// Só números, com o caminho da chave (`response.usage.input_tokens`); nenhum texto sai daqui.
fn numeric_leaves(value: &serde_json::Value) -> Vec<(String, String)> {
    use serde_json::Value;
    fn walk(value: &Value, path: &str, out: &mut Vec<(String, String)>) {
        if out.len() >= 80 { return; }
        match value {
            Value::Number(n) => out.push((path.to_owned(), n.to_string())),
            Value::Object(map) => for (key, v) in map { walk(v, &if path.is_empty() { key.clone() } else { format!("{path}.{key}") }, out); },
            Value::Array(items) => for (i, v) in items.iter().enumerate() { walk(v, &format!("{path}[{i}]"), out); },
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, "", &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // O relógio parado do tokio dá o instante de origem; o teste só soma a ele.
    #[tokio::test(start_paused = true)]
    async fn arrival_separates_loss_lateness_and_skipped_silence() {
        let (mut arrival, mut window, t0) = (Arrival::default(), Window::default(), tokio::time::Instant::now().into_std());
        let ms = |n: u64| t0 + Duration::from_millis(n);
        arrival.observe((1, 1), 0, ms(0), &mut window);
        arrival.observe((2, 2), 20_000, ms(20), &mut window);
        assert_eq!((window.lost, window.late_max_ms, window.skipped_max_ms), (0, 0, 0), "no ritmo");
        arrival.observe((3, 3), 40_000, ms(200), &mut window);
        assert_eq!(window.late_max_ms, 160, "20 ms de áudio levaram 180 ms: atraso da rede");
        arrival.observe((6, 6), 100_000, ms(260), &mut window);
        assert_eq!(window.lost, 2, "4 e 5 faltaram");
        arrival.observe((7, 7), 500_000, ms(660), &mut window);
        assert_eq!(window.skipped_max_ms, 380, "numeração seguida, relógio pulou: silêncio que o servidor não mandou");
        assert_eq!(window.late_max_ms, 160, "o salto chegou no tempo dele");
        arrival.observe((5, 5), 80_000, ms(670), &mut window);
        assert_eq!(window.lost, 2, "atrasado fora de ordem não volta o relógio nem conta perda de novo");
    }

    #[test]
    fn stray_first_packet_is_dropped_and_stream_opens_on_consecutive_pair() {
        let from: SocketAddr = "1.2.3.4:5".parse().unwrap();
        let mut start = RtpStart::default();
        // Medido: pacote solto seq 29604, depois o fluxo recomeça em 18768.
        assert!(matches!(start.admit(29604, b"stray", from), Admit::Hold));
        assert!(matches!(start.admit(18768, b"first", from), Admit::Hold));
        assert!(matches!(start.admit(18769, b"second", from), Admit::Release(held, _) if held == b"first"));
        assert!(matches!(start.admit(18770, b"third", from), Admit::Pass));
        let mut wrap = RtpStart::default();
        assert!(matches!(wrap.admit(u16::MAX, b"a", from), Admit::Hold));
        assert!(matches!(wrap.admit(0, b"b", from), Admit::Release(..)));
    }

    #[test]
    fn offer_has_opus_audio_and_events_channel() {
        let offer = offer_on(IpAddr::from([127, 0, 0, 1])).expect("oferta no loopback");
        assert!(offer.sdp.starts_with("v=0"));
        assert!(offer.sdp.contains("m=audio"));
        assert!(offer.sdp.to_lowercase().contains("opus/48000"));
        assert!(offer.sdp.contains("webrtc-datachannel"));
    }

    #[test]
    fn a_device_offer_is_answered_with_opus_and_every_address_it_may_reach() {
        let offer = offer_on(IpAddr::from([127, 0, 0, 1])).expect("oferta no loopback");
        let ips = [IpAddr::from([127, 0, 0, 1]), IpAddr::from([10, 1, 2, 3])];
        let answer = answer(&offer.sdp, &ips).expect("resposta à oferta");
        assert!(answer.sdp.to_lowercase().contains("opus/48000") && answer.sdp.contains("webrtc-datachannel"), "{}", answer.sdp);
        assert_eq!(offered_ips(&answer.sdp), [ips[1], ips[0]], "um candidato por endereço");
        let link = accepted(offer, &answer.sdp, |_| {}).expect("quem ofereceu aceita a resposta");
        assert!(link.mid.is_some());
    }

    #[test]
    fn the_offer_to_our_server_carries_the_vpn_and_the_internet_address() {
        let (route, vpn, outside) = (IpAddr::from([10, 1, 2, 3]), IpAddr::from([100, 64, 0, 9]), SocketAddr::from(([203, 0, 113, 5], 5000)));
        let offer = offer_with(route, Some(vpn), |_| Some(outside)).expect("oferta ao servidor");
        assert_eq!(offered_ips(&offer.sdp), [route, vpn, outside.ip()]);
        assert!(has_public_address(&offer.sdp));
    }

    /// O firewall de quem responde só deixa entrar o áudio de quem ele chamou antes.
    #[test]
    fn whoever_answers_calls_the_address_of_the_phone_first() {
        let offer = offer_on(IpAddr::from([127, 0, 0, 1])).expect("oferta no loopback");
        // As linhas de um iPhone: IPv4, IPv6 e TCP, com os campos que a libwebrtc acrescenta.
        let phone = "a=candidate:1 1 udp 2122194687 192.168.0.7 50001 typ host generation 0 network-id 1 network-cost 10\r\n\
            a=candidate:2 1 udp 2122262783 fd00::7 50002 typ host generation 0 network-id 2 network-cost 10\r\n\
            a=candidate:3 1 tcp 1518214911 192.168.0.7 9 typ host tcptype active generation 0 network-id 1 network-cost 10\r\n\
            a=candidate:4 1 udp 1685987071 198.51.100.7 50003 typ srflx raddr 192.168.0.7 rport 50001 generation 0 network-id 1 network-cost 10\r\n";
        let own = offer.sdp.lines().find(|line| line.starts_with("a=candidate:")).expect("candidato da oferta");
        let sdp = offer.sdp.replacen(&format!("{own}\r\n"), phone, 1);
        let (home, outside) = (IpAddr::from([192, 168, 0, 2]), SocketAddr::from(([203, 0, 113, 5], 5000)));
        let answer = answer_with(&sdp, &[home], Some(home), |_| Some(outside)).expect("resposta à oferta");
        assert_eq!(offered_ips(&answer.sdp), [home, outside.ip()], "o aparelho recebe os dois endereços desta máquina");
        let mut rtc = answer.link.rtc;
        let (start, mut called) = (Instant::now(), Vec::new());
        for step in 0..100 {
            rtc.handle_input(Input::Timeout(start + Duration::from_millis(step * 20))).expect("o relógio anda");
            while let Ok(Output::Transmit(sent)) = rtc.poll_output() { called.push(sent.destination); }
        }
        for phone in [SocketAddr::from(([192, 168, 0, 7], 50001)), SocketAddr::from(([198, 51, 100, 7], 50003))] {
            assert!(called.contains(&phone), "{phone} em {called:?}");
        }
    }

    #[test]
    fn an_offer_that_is_not_sdp_or_has_no_address_to_answer_on_is_refused() {
        assert!(matches!(answer("oi", &[IpAddr::from([127, 0, 0, 1])]), Err(RtcError::Answer)));
        let offer = offer_on(IpAddr::from([127, 0, 0, 1])).expect("oferta no loopback");
        assert!(matches!(answer(&offer.sdp, &[]), Err(RtcError::Network)));
    }

    #[test]
    fn offered_ips_keep_only_ipv4_candidates() {
        let sdp = "v=0\r\na=candidate:1 1 udp 2130706431 192.168.0.7 5000 typ host\r\n\
            a=candidate:2 1 udp 2130706431 abc.local 5000 typ host\r\na=candidate:3 1 udp 2130706431 fd00::1 5000 typ host\r\n\
            a=candidate:4 1 udp 1694498815 100.64.0.9 5001 typ host\r\na=candidate:5 2 udp 1 192.168.0.7 5002 typ host\r\n";
        assert_eq!(offered_ips(sdp), [IpAddr::from([100, 64, 0, 9]), IpAddr::from([192, 168, 0, 7])]);
    }

    #[test]
    fn numeric_leaves_keep_paths_and_drop_strings() {
        let event = serde_json::json!({"type": "session.usage.updated", "response": {"usage": {"input_tokens": 123, "details": [{"cached": 4.5}], "model": "gpt"}}, "ok": true});
        let mut leaves = numeric_leaves(&event);
        leaves.sort();
        assert_eq!(leaves, vec![("response.usage.details[0].cached".to_owned(), "4.5".to_owned()), ("response.usage.input_tokens".to_owned(), "123".to_owned())]);
    }

    #[test]
    fn event_type_reads_only_the_type() {
        assert_eq!(event_type(br#"{"type":"session.created","transcript":"oi"}"#), "session.created");
        assert_eq!(event_type(b"not json"), "?");
    }
}
