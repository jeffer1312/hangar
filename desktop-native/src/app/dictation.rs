use super::*;
use std::sync::Mutex;

mod clips;
mod keep;
mod segments;
mod voices;
use clips::ClipDraft;
use keep::Kept;
pub(super) use clips::Clip;
pub(super) use voices::{bench_key, voice_request};

const STYLES: [&str; 3] = ["limpar", "prosa", "briefing"];
/// Teto da configuração `dictation_max_minutes`: até aqui o limite pode subir com a gravação em curso.
const MAX_SECONDS: u64 = 30 * 60;
/// O WAV de teste não passa do teto.
#[cfg(test)]
const PCM_LIMIT: usize = pcm_limit(MAX_SECONDS);
/// Os tempos que o menu da pílula oferece, em minutos.
const LIMIT_MINUTES: [u64; 5] = [5, 10, 15, 20, 30];
/// O que o "+5 min" do último minuto acrescenta.
const LIMIT_STEP: u64 = 5 * 60;
const fn pcm_limit(seconds: u64) -> usize { 16_000 * 2 * seconds as usize }
const SILENCE: Duration = Duration::from_secs(2);
const COUNTDOWN: Duration = Duration::from_secs(3);
pub(crate) const PILL_BARS: usize = 20;
/// Cabe "30:00" nos dois tempos: a área guardada pede largura certa.
pub(crate) const PILL_WIDTH: f32 = 312.;
/// O que o "+5 min" ocupa ao lado do limite.
const PILL_MORE_WIDTH: f32 = 84.;
pub(crate) const PILL_HEIGHT: f32 = 44.;
const PILL_GAP: f32 = 10.;
const PILL_BAR_MIN: f32 = 4.;
const PILL_BAR_MAX: f32 = 24.;

/// Quanto já foi gravado e o limite, em segundos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PillClock { pub(crate) elapsed: u64, pub(crate) max: u64 }

impl PillClock {
    fn last_minute(self) -> bool { self.max.saturating_sub(self.elapsed) <= 60 }
    /// O limite depois do "+5 min"; `None` fora do último minuto ou já no teto.
    fn extended(self) -> Option<u64> { (self.last_minute() && self.max < MAX_SECONDS).then(|| (self.max + LIMIT_STEP).min(MAX_SECONDS)) }
    /// O menu não oferece o que pararia a gravação na hora.
    fn choices(self) -> Vec<u64> { LIMIT_MINUTES.into_iter().map(|minutes| minutes * 60).filter(|seconds| *seconds > self.elapsed).collect() }
    fn share(self) -> f32 { (self.elapsed as f32 / self.max.max(1) as f32).min(1.) }
    fn ink(self, calm: Hsla) -> Hsla { if self.last_minute() { theme::warning_text() } else { calm } }
}

/// "/ 10:00" com a seta: abre o menu do limite na janela; na miniatura da novidade é só o desenho.
pub(crate) fn limit_button(clock: PillClock, cx: &App) -> Button {
    let (max, ink) = (crate::audio::clock(clock.max as f64), clock.ink(theme::muted()));
    Button::new("dictation-limit").custom(ButtonCustomVariant::new(cx).color(theme::hover()).foreground(ink).hover(theme::hover()).active(theme::hover()))
        // A variante sozinha pinta o repouso a 20% da cor.
        .bg(theme::hover()).flex_shrink_0().h(px(26.)).px(px(9.)).rounded_full().accessibility_label(format!("{}: {max}", tr("voice_dictation_max")))
        .child(div().flex().items_center().gap(px(4.)).font_family(theme::MONO).text_size(px(14.)).text_color(ink).whitespace_nowrap()
            .child(format!("/ {max}")).child(chrome::small_icon(IconName::ChevronDown, 12., ink)))
}

/// Altura das barras da pílula: a amostra mais nova no centro, e as velhas saem para as duas pontas.
fn pill_heights(bars: &std::collections::VecDeque<f32>) -> [f32; PILL_BARS] {
    std::array::from_fn(|index| {
        let from_center = PILL_BARS / 2 - 1 - index.min(PILL_BARS - 1 - index);
        let level = bars.iter().rev().nth(from_center).copied().unwrap_or(0.);
        PILL_BAR_MIN + level.clamp(0., 1.) * (PILL_BAR_MAX - PILL_BAR_MIN)
    })
}

/// A pílula da gravação por dado simples: a janela e a miniatura da novidade (`crate::news`) desenham a mesma. `shown` são
/// as barras do centro que cabem na largura dada; sem `clock` (cartão estreito), só a onda.
pub(crate) fn recording_pill(level: f32, bars: &std::collections::VecDeque<f32>, shown: usize, clock: Option<PillClock>, controls: Vec<AnyElement>) -> AnyElement {
    let radius = px(PILL_HEIGHT / 2.);
    let heights = pill_heights(bars);
    let wave = if clock.is_some_and(PillClock::last_minute) { theme::warning() } else { theme::accent() };
    let pill = div().id("dictation-status").role(Role::Status).aria_label(tr("dictation_active")).size_full().relative()
        .flex().items_center().justify_center().gap(px(10.)).rounded(radius).border_1().border_color(theme::border_strong())
        .bg(theme::popup_fill(theme::raised())).shadow(theme::popover_shadow())
        .when(clock.is_some(), |el| el.child(div().flex_shrink_0().size(px(8.)).rounded_full().bg(theme::danger())))
        .child(div().id("dictation-level").role(Role::Meter).aria_label(tr("dictation_level"))
            .aria_min_numeric_value(0.).aria_max_numeric_value(100.).aria_numeric_value((level * 100.) as f64)
            .flex_shrink_0().flex().items_center().gap(px(2.))
            .children(heights[(PILL_BARS - shown) / 2..][..shown].iter().map(|height| div().flex_shrink_0().w(px(3.)).h(px(*height))
                .rounded(px(1.5)).bg(wave))))
        .when_some(clock, |el, clock| el
            .child(div().flex_shrink_0().font_family(theme::MONO).text_size(px(14.)).text_color(clock.ink(theme::text()))
                .child(crate::audio::clock(clock.elapsed as f64)))
            .children(controls)
            // O recorte da GPUI é retangular: a linha começa e acaba onde o canto redondo já a comporta.
            .child(div().absolute().bottom(px(1.)).left(px(16.)).right(px(16.)).h(px(3.)).rounded(px(1.5)).bg(theme::border())
                .child(div().h_full().w(relative(clock.share())).rounded(px(1.5)).bg(wave))));
    if appearance::get().surface_material == appearance::SurfaceMaterial::Glass { chrome::Glass::new(pill, radius).into_any_element() }
    else { pill.into_any_element() }
}

/// O microfone gravando vira parar.
pub(crate) fn stop_button() -> Button {
    Button::new("dictation-toggle").ghost().size_7().rounded_md().child(div().size_3().rounded_sm().bg(theme::danger()))
}

fn organization_warning(value:&Value)->Option<String> {
    let warning=value["aviso"].as_str().filter(|s|!s.is_empty())?;
    let Some(code)=value["organization_code"].as_str().filter(|code|!code.is_empty()) else{return Some(warning.into())};
    let message=tr(code);
    let message=if message==code {warning.into()} else {message};
    Some(if let Some(transcription)=value["aviso_transcricao"].as_str().filter(|s|!s.is_empty()) {format!("{transcription} · {message}")}else{message})
}

#[derive(Clone, Default)]
struct OrganizationSelection {
    mode: String,
    claude_model: String,
    codex_model: String,
    supported: bool,
    include_recent_messages: bool,
    max_seconds: u64,
    /// Há quem transcreva: a lista de serviços ou a chave do serviço único (a regra de `transcribe_status`).
    transcription: bool,
}
impl OrganizationSelection {
    /// Modo desconhecido volta como `Err(modo)`: tratá-lo como "none" mandaria o ditado sem organizar calado.
    fn read(value:&Value)->Result<Self,String> {
        let field=|key:&str|value["campos"][key]["valor"].as_str().unwrap_or("").to_owned();
        let mode=field("dictation_organization_mode");
        if !matches!(mode.as_str(),""|"none"|"harness"|"external_api") { return Err(mode); }
        Ok(Self{mode:if mode.is_empty(){"none".into()}else{mode},
            claude_model:field("dictation_claude_model"),codex_model:field("dictation_codex_model"),
            include_recent_messages:value["campos"]["dictation_include_recent_messages"]["valor"].as_bool().unwrap_or(false),
            supported:value["campos"].get("dictation_organization_mode").is_some(),
            max_seconds:Self::max_minutes(&value["campos"]["dictation_max_minutes"]["valor"])*60,
            transcription:value["campos"]["transcription_providers"]["valor"].as_array().is_some_and(|list|!list.is_empty())
                ||value["campos"]["groq_api_key"]["definido"].as_bool()==Some(true)})
    }
    /// 0, ausente ou ilegível vale 5 min, como no servidor; acima de 30 o servidor não aceita.
    fn max_minutes(value:&Value)->u64 {
        value.as_u64().or_else(||value.as_str().and_then(|s|s.trim().parse().ok())).filter(|m|*m>0).unwrap_or(5).min(30)
    }
    fn options(&self,session:Option<&SessionInfo>)->api::DictationOptions {
        api::DictationOptions{mode:if self.mode.is_empty(){"none".into()}else{self.mode.clone()},
            model:session.filter(|_|self.mode=="harness").map(|session|if session.provider=="codex"{self.codex_model.clone()}else{self.claude_model.clone()}),
            generation:session.and_then(|session|session.lifecycle_id.clone().or_else(||session.jsonl.clone())),
            account:session.and_then(|session|session.conta.clone()),rust_capable:self.supported,
            include_recent_messages:self.mode!="none"&&self.include_recent_messages}
    }
}

/// O detector de `packages/core/src/vad.ts` (`passoVad`); o corte em pedaços usa o mesmo.
#[derive(Default)]
pub(super) struct Vad {
    peak: f32,
    last: Option<Instant>,
    pub(super) quiet_since: Option<Instant>,
}

impl Vad {
    pub(super) fn step(&mut self, rms: f32, now: Instant) -> bool {
        let elapsed = self.last.map(|last| now.duration_since(last).as_secs_f32() * 1000.).unwrap_or(0.);
        self.last = Some(now);
        let decayed = self.peak * 0.98_f32.powf(elapsed / 55.);
        self.peak = if rms > decayed { decayed + (rms - decayed) * 0.08 } else { decayed };
        if self.peak <= 0.01 || rms >= self.peak * 0.25 {
            self.quiet_since = None;
            return false;
        }
        let since = *self.quiet_since.get_or_insert(now);
        now.duration_since(since) >= SILENCE
    }
}

/// Junta os canais num só e reduz para 16 kHz pela média de cada janela: o formato que o backend transcreve.
struct Downmix {
    channels: usize,
    step: f64,
    phase: f64,
    sum: f32,
    count: u32,
    last: f32,
    limit: usize,
}

impl Downmix {
    fn new(channels: u16, rate: u32, limit: usize) -> Self {
        Self { channels: channels.max(1) as usize, step: rate as f64 / 16_000., phase: 0., sum: 0., count: 0, last: 0., limit }
    }

    fn push<T: Copy>(&mut self, data: &[T], sample: impl Fn(T) -> f32, out: &mut Vec<u8>) {
        for frame in data.chunks(self.channels) {
            let mono = frame.iter().map(|value| sample(*value)).sum::<f32>() / frame.len() as f32;
            self.sum += mono;
            self.count += 1;
            self.phase += 1.;
            while self.phase >= self.step {
                self.phase -= self.step;
                if self.count > 0 { self.last = self.sum / self.count as f32; self.sum = 0.; self.count = 0; }
                if out.len() + 2 > self.limit { return; }
                out.extend_from_slice(&((self.last.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
            }
        }
    }
}

struct Recorder {
    stream: Option<cpal::Stream>,
    failed: Arc<std::sync::atomic::AtomicBool>,
    pcm: Arc<Mutex<Vec<u8>>>,
    sampled: usize,
    last_signal: (f32, f32),
    last_pcm_at: Option<Instant>,
}

impl Recorder {
    fn start() -> Result<Self, Failure> {
        let mut recorder = Self { stream: None, failed: Default::default(), pcm: Default::default(),
            sampled: 0, last_signal: (0., 0.), last_pcm_at: None };
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let device = cpal::default_host().default_input_device().ok_or_else(|| Failure::local("dictation_no_microphone"))?;
        let config = device.default_input_config().map_err(|error| {
            eprintln!("dictation config: {error}");
            Failure::local("dictation_recorder_error")
        })?;
        // Folga sobre a parada: o relógio do microfone desvia, e o buffer cheio antes dela cortaria o fim calado.
        let limit = pcm_limit(MAX_SECONDS + 5);
        // Reserva o teto inteiro de uma vez, porque o limite pode subir no meio: crescer o Vec dentro da função de áudio
        // copiaria megabytes em tempo real.
        *recorder.pcm.lock().unwrap() = Vec::with_capacity(limit);
        let (pcm, failed) = (recorder.pcm.clone(), recorder.failed.clone());
        let mut mix = Downmix::new(config.channels(), config.sample_rate(), limit);
        let on_error = move |error: cpal::Error| {
            eprintln!("dictation stream: {error}");
            // Estouro de buffer perde um pedaço e segue; o resto é microfone sumido ou captura parada.
            if !matches!(error.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied) {
                failed.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        };
        macro_rules! input {
            ($t:ty, $to_f32:expr) => {
                device.build_input_stream::<$t, _, _>(config.clone().into(),
                    move |data, _| mix.push(data, $to_f32, &mut pcm.lock().unwrap()), on_error, None)
            };
        }
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => input!(f32, |v: f32| v),
            cpal::SampleFormat::I16 => input!(i16, |v: i16| v as f32 / 32768.),
            cpal::SampleFormat::I32 => input!(i32, |v: i32| v as f32 / 2_147_483_648.),
            cpal::SampleFormat::U16 => input!(u16, |v: u16| (v as f32 - 32768.) / 32768.),
            cpal::SampleFormat::U8 => input!(u8, |v: u8| (v as f32 - 128.) / 128.),
            cpal::SampleFormat::I8 => input!(i8, |v: i8| v as f32 / 128.),
            cpal::SampleFormat::F64 => input!(f64, |v: f64| v as f32),
            other => {
                eprintln!("dictation format: {other:?}");
                return Err(Failure::local("dictation_recorder_error"));
            }
        }.map_err(|error| {
            eprintln!("dictation open: {error}");
            Failure::local("dictation_recorder_error")
        })?;
        stream.play().map_err(|error| {
            eprintln!("dictation play: {error}");
            Failure::local("dictation_recorder_error")
        })?;
        recorder.stream = Some(stream);
        Ok(recorder)
    }

    fn failed(&self) -> bool { self.failed.load(std::sync::atomic::Ordering::Relaxed) }

    fn signal(&mut self) -> (f32, f32) {
        let bytes = self.pcm.lock().unwrap();
        let end = bytes.len() & !1;
        let start = self.sampled.min(end);
        self.sampled = end;
        // O sistema entrega blocos; um intervalo sem bloco ainda é áudio recente, mas uma captura travada não é fala eterna.
        if start == end {
            return if self.last_pcm_at.is_some_and(|at| at.elapsed() < Duration::from_millis(4096 / 32 + 55)) {
                self.last_signal
            } else { (0., 0.) };
        }
        let mut peak: f32 = 0.;
        let mut sum = 0.;
        let mut count = 0;
        for sample in bytes[start..end].chunks_exact(2) {
            let value = i16::from_le_bytes([sample[0], sample[1]]) as f32 / 32768.;
            peak = peak.max(value.abs());
            sum += value * value;
            count += 1;
        }
        self.last_signal = (peak, if count == 0 { 0. } else { (sum / count as f32).sqrt() });
        self.last_pcm_at = Some(Instant::now());
        self.last_signal
    }

    fn finish(mut self) -> Result<Vec<u8>, Failure> {
        drop(self.stream.take());
        let pcm = self.pcm.lock().unwrap();
        voiced_wav(&pcm).ok_or_else(|| Failure::local("dictation_empty_audio"))
    }
}

/// Só zeros é captura muda (permissão negada no macOS entrega silêncio): o Whisper inventaria texto.
fn voiced_wav(pcm: &[u8]) -> Option<Vec<u8>> {
    let pcm = &pcm[..pcm.len() & !1];
    pcm.iter().any(|byte| *byte != 0).then(|| wav(pcm))
}

pub(super) fn wav(pcm: &[u8]) -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data");
    bytes.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    bytes.extend_from_slice(pcm);
    bytes
}

#[cfg(test)]
fn wav_pcm(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() > PCM_LIMIT + 4096 || bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" { return None; }
    let (mut offset, mut format, mut data) = (12usize, false, None);
    while offset + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        let chunk = bytes.get(offset + 8..offset.checked_add(8)?.checked_add(size)?)?;
        match &bytes[offset..offset + 4] {
            b"fmt " => format = chunk.get(..16) == Some(&b"\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0"[..]),
            b"data" => data = Some(chunk), _ => {}
        }
        offset += 8 + size + (size % 2);
    }
    data.filter(|pcm| format && !pcm.is_empty() && pcm.len() <= PCM_LIMIT && pcm.len() % 2 == 0)
}

/// Sessão que recebe o texto do ditado, capturada ao começar a gravar ou a transcrever um arquivo, com a conexão da
/// máquina dela: o pedido segue para ela mesmo com outra sessão aberta.
#[derive(Clone)]
pub(super) struct DictationTarget { key: SessionKey, life: Option<String>, api: Api }

/// Onde o resultado de um ditado vai parar.
#[derive(Debug, PartialEq)]
enum Place { Open, Away(SessionKey), Gone }

/// A sessão de `key` na lista. A vida não muda com o nome nem com o `/clear`; sem ela, a renomeada se acha pelo transcript.
fn same_session<'a>(key: &SessionKey, life: Option<&str>, list: impl Iterator<Item = &'a SessionInfo> + Clone) -> Option<&'a SessionInfo> {
    list.clone().find(|s| s.name == key.name && s.lifecycle_id.as_deref() == life)
        .or_else(|| list.clone().find(|s| life.is_some() && s.lifecycle_id.as_deref() == life))
        .or_else(|| list.clone().find(|s| life.is_none() && s.jsonl.as_deref() == Some(key.jsonl.as_str())))
}

/// Mesma sessão = mesma vida (`same_session`), e a chave devolvida já é a do nome e do transcript de agora. Sem lista confiável da máquina (`None`: não lida, com erro, peer
/// desligado, convite encerrado) não dá para dizer que a sessão acabou, e o texto vai para o rascunho da chave guardada.
fn place(target: &DictationTarget, open: Option<&SessionInfo>, list: Option<&[SessionInfo]>) -> Place {
    let life = target.life.as_deref();
    if open.is_some_and(|open| same_session(&target.key, life, std::iter::once(open)).is_some()) { return Place::Open; }
    let Some(list) = list else { return Place::Away(target.key.clone()) };
    match same_session(&target.key, life, list.iter()) {
        Some(session) => Place::Away(SessionKey::new(&target.key.server, session).unwrap_or_else(|| target.key.clone())),
        None => Place::Gone,
    }
}

/// O que sair da tela do ditado faz com ele.
#[derive(Debug, PartialEq)]
enum OnLeave { Keep, Stop, Cancel }

/// Grava o áudio nos anexos da sessão (disco desta máquina ou `POST /upload`) e transcreve o arquivo salvo
/// (`?arquivo=`). O caminho volta mesmo quando a transcrição falha; falha ao gravar não tem caminho, e o "de novo"
/// tenta de novo com a cópia em memória.
/// `uploaded` marca o fim da subida, para o `dictation.client_timing`.
async fn upload_and_transcribe(api: Api, uploads: disk::Uploads, name: String, bytes: Vec<u8>, style: Option<&'static str>, options: api::DictationOptions,
    uploaded: impl FnOnce()) -> (Option<String>, Result<Value, Failure>) {
    let saved = upload_dictation(api.clone(), uploads, name.clone(), bytes).await;
    uploaded();
    transcribe_uploaded(api, name, saved, style, options).await
}

type UploadResult = Option<Result<String, Failure>>;
type UploadSender = tokio::sync::watch::Sender<UploadResult>;

/// Subida do arquivo inteiro de uma gravação em pedaços. `id` não muda com versões e "de novo": o caminho que chega
/// depois ainda vale para a mesma gravação, e o "de novo" espera esta subida em vez de mandar o áudio outra vez.
struct Upload { id: u64, done: tokio::sync::watch::Receiver<UploadResult> }

/// Outra versão de um áudio do rascunho pedida ao servidor. `before`: o dono, o destino e o erro do ditado em curso antes
/// dela, que voltam quando ela acaba.
struct Revising { id: u64, before: (Option<SessionOwner>, Option<DictationTarget>, Option<String>) }

/// O nome do arquivo no fim de um caminho do servidor.
fn file_of(path: &str) -> Option<&str> { path.rsplit(['/', '\\']).next().filter(|name| !name.is_empty()) }

/// Com sessão os bytes vão inteiros para a subida; sem ela ficam para o corpo do `/transcribe` da volta ao caminho de
/// sempre. Nunca os dois: seria mais uma cópia do WAV em memória até o fim.
fn whole_file<U>(session: Option<String>, uploads: Option<U>, bytes: Vec<u8>) -> (Option<(String, U, Vec<u8>)>, Option<Vec<u8>>) {
    match (session, uploads) {
        (Some(name), Some(uploads)) => (Some((name, uploads, bytes)), None),
        _ => (None, Some(bytes)),
    }
}

/// O caminho da subida em voo, quando ela der certo; sem subida ou com ela falha, `upload` manda o áudio de novo.
async fn uploaded_or_upload(pending: Option<tokio::sync::watch::Receiver<UploadResult>>, upload: impl Future<Output = Result<String, Failure>>)
    -> Result<String, Failure> {
    if let Some(mut done) = pending
        && let Ok(result) = done.wait_for(Option::is_some).await
        && let Some(Ok(path)) = result.clone() { return Ok(path); }
    upload.await
}

type WholeUpload = std::pin::Pin<Box<dyn Future<Output = Result<String, Failure>> + Send>>;

/// O áudio inteiro de uma gravação em pedaços. No disco desta máquina a gravação já começa; pela rede, só quando for
/// esperada: em rede fraca ela tomava a banda do último pedaço e da organização.
fn whole_upload(local: bool, upload: impl Future<Output = Result<String, Failure>> + Send + 'static) -> WholeUpload {
    if !local { return Box::pin(upload); }
    let job = super::dictation_pieces::Job::spawn(&tokio::runtime::Handle::current(), upload);
    Box::pin(async move { job.join().await.unwrap_or_else(|| Err(Failure::local("invalid_response"))) })
}

/// O caminho do áudio nos anexos da sessão.
async fn upload_dictation(api: Api, uploads: disk::Uploads, name: String, bytes: Vec<u8>) -> Result<String, Failure> {
    match uploads {
        disk::Uploads::Remote => api.upload_audio(&name, "ditado.wav", bytes).await,
        local => local.upload(&api, &name, "ditado.wav", bytes, None, |_, _| {}).await,
    }.map(|saved| saved.path)
}

async fn transcribe_uploaded(api: Api, name: String, saved: Result<String, Failure>, style: Option<&'static str>, options: api::DictationOptions)
    -> (Option<String>, Result<Value, Failure>) {
    let path = match saved {
        Ok(path) => path,
        Err(error) => return (None, Err(error)),
    };
    let file = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned();
    let result = api.dictate_saved(&name, &file, style, &options).await;
    (Some(path), result)
}

/// Organiza `raw` pelo `/ditado/relimpar` com as escolhas congeladas ao gravar; a resposta leva o cru junto.
async fn reorganize(api: &Api, raw: &str, style: &str, session: Option<&str>, options: &api::DictationOptions, references: Option<Value>)
    -> Result<Value, Failure> {
    api.server_send(reqwest::Method::POST, &["ditado", "relimpar"], Some(json!({"texto": raw, "estilo": style,
        "session":session,"generation":options.generation,"organization_mode":options.mode,"organization_model":options.model,"organization_account":options.account,
        "include_recent_messages":options.include_recent_messages,"recent_messages":references})), 210).await
        .and_then(|mut value| {
            let fields = value.as_object_mut().ok_or_else(|| Failure::local("invalid_response"))?;
            fields.insert("raw".into(), json!(raw));
            Ok(value)
        })
}

/// O 503 daqui é da organização: o `dictation_failure` mandaria configurar a transcrição, que funcionou.
fn organization_failure(error: &Failure) -> String {
    if error.status == Some(503) { tr(&error.detail) } else { Hangar::dictation_failure(error) }
}

/// O cru dos pedaços organizado uma vez, como o `/transcribe` faria com o arquivo inteiro: sem organização (`none`), o
/// resultado é o próprio cru, no formato que o servidor devolve.
/// Organização que falha entrega o cru com a causa: voltar ao arquivo inteiro repetiria a transcrição na mesma rede.
/// Devolve também a falha dela, para o log; `transcribed_all` recebe o cru no fim da transcrição, antes da organização.
async fn organize_pieces<F: Future<Output = ()>>(api: &Api, jobs: Vec<Option<super::dictation_pieces::PieceJob>>, session: Option<&str>, style: Option<&'static str>,
    options: &api::DictationOptions, transcribed_all: impl FnOnce(Value) -> F) -> Result<(Value, Option<Failure>), Failure> {
    // O relimpar exige estilo; antes de ler o salvo, o arquivo inteiro deixa o servidor usar o dele. Conferido antes dos
    // pedaços: esperá-los só para voltar ao arquivo inteiro atrasa o texto.
    let style = if options.mode == "none" { None } else { Some(style.ok_or_else(|| Failure::local("style_unknown"))?) };
    let transcribed = super::dictation_pieces::transcribed(jobs).await?;
    // Pedaços sem texto: o arquivo inteiro ainda pode ter, como no celular.
    if transcribed.raw.trim().is_empty() { return Err(Failure::local("pieces_empty")); }
    let mut failed = None;
    let mut value = json!({"text": transcribed.raw, "raw": transcribed.raw, "organization_mode": options.mode, "estilo_aplicado": "cru",
        "aviso": null, "organization_code": null});
    // Sem o aviso da transcrição: ele vem com o resultado final, e apareceria duas vezes.
    transcribed_all(value.clone()).await;
    if let Some(style) = style {
        let organized = reorganize(api, &transcribed.raw, style, session, options, None).await.and_then(|value| {
            if value["text"].as_str().is_none_or(|text| text.trim().is_empty()) { Err(Failure::local("invalid_response")) } else { Ok(value) }
        });
        match organized {
            Ok(organized) => value = organized,
            Err(error) => {
                value["aviso"] = json!(format!("{} · {}", tr("dictation_organization_failed"), organization_failure(&error)));
                failed = Some(error);
            }
        }
    }
    Ok((super::dictation_pieces::with_transcription(value, &transcribed), failed))
}

/// `dictation.client_timing` do nativo, no mesmo formato do `detalhe` do app: o nativo não tem diário próprio, a
/// linha vai ao `native.log`. Sem texto nem caminho.
fn timing_line(stop_to_file: Duration, upload: Duration, transcribe: Duration, total: Duration, failure: Option<&Failure>,
    warning: Option<&str>) -> String {
    let status = match failure {
        None => warning.map_or_else(|| "nivel=ok".to_owned(), |code| format!("nivel=aviso codigo={code}")),
        Some(f) => format!("nivel=erro codigo={}", f.code.clone().or_else(|| f.status.map(|s| s.to_string())).unwrap_or_else(|| "failed".into())),
    };
    steps_line(&status, stop_to_file, upload, transcribe, total)
}

fn steps_line(status: &str, stop_to_file: Duration, upload: Duration, transcribe: Duration, total: Duration) -> String {
    format!("dictation.client_timing {status} stop_to_file_ms={} upload_ms={} transcribe_ms={} total_ms={}",
        stop_to_file.as_millis(), upload.as_millis(), transcribe.as_millis(), total.as_millis())
}

/// Relógio do ditado da parada à resposta. Descartado antes de `finish` (cancelar aborta a tarefa), grava a linha
/// com a etapa em curso: quem cancela costuma cancelar justo a etapa lenta. `path`: marca do ditado em pedaços no fim
/// da linha (` path=pieces …`, ` path=pieces_fallback`), para comparar com o arquivo inteiro.
struct ClientTiming { stopped: Instant, stop_to_file: Duration, sent: Instant, upload: Option<Duration>, stage: Option<&'static str>, log: fn(&str),
    path: String,
    /// Código do que falhou sem impedir o texto: a linha sai `nivel=aviso`.
    warning: Option<&'static str> }

impl ClientTiming {
    fn new(stopped: Instant, stop_to_file: Duration, uploads: bool, log: fn(&str)) -> Self {
        Self { stopped, stop_to_file, sent: Instant::now(), upload: None, stage: Some(if uploads { "upload" } else { "transcribe" }), log,
            path: String::new(), warning: None }
    }

    fn uploaded(&mut self) {
        self.upload = Some(self.sent.elapsed());
        self.stage = Some("transcribe");
    }

    fn steps(&self) -> (Duration, Duration) {
        let sent = self.sent.elapsed();
        let upload = self.upload.unwrap_or(if self.stage == Some("upload") { sent } else { Duration::ZERO });
        (upload, sent.saturating_sub(upload))
    }

    fn finish(mut self, failure: Option<&Failure>) {
        self.stage = None;
        let (upload, transcribe) = self.steps();
        (self.log)(&(timing_line(self.stop_to_file, upload, transcribe, self.stopped.elapsed(), failure, self.warning) + &self.path));
    }
}

impl Drop for ClientTiming {
    fn drop(&mut self) {
        let Some(stage) = self.stage else { return };
        let (upload, transcribe) = self.steps();
        (self.log)(&(steps_line(&format!("nivel=aviso codigo=cancelled etapa={stage}"), self.stop_to_file, upload, transcribe, self.stopped.elapsed())
            + &self.path));
    }
}

/// Nome do dono do ditado no Assistente: fora de `[A-Za-z0-9._-]`, nenhuma sessão se chama assim.
const ASSISTANT_OWNER: &str = ":assistant";
/// O do "Fazer um pedido" da Bancada.
const BENCH_OWNER: &str = ":bench-request";

/// O que o microfone de um campo fora do compositor mostra: gravando, transcrevendo, se pode começar e a falha dele.
pub(super) struct FieldMic { pub(super) recording: bool, pub(super) transcribing: bool, pub(super) ready: bool, pub(super) error: Option<String> }

#[derive(Default)]
pub(super) struct Dictation {
    organization: Option<(String,OrganizationSelection)>,
    snapshot: Option<api::DictationOptions>,
    snapshot_style: Option<&'static str>,
    pending_send: Option<SendIntent>,
    seq: u64,
    owner: Option<SessionOwner>,
    /// Sessão que recebe o texto; `None` na tela sem sessão, onde sair dela cancela como antes.
    target: Option<DictationTarget>,
    recorder: Option<Recorder>,
    /// Pedaços já mandados durante a gravação; fora do `request`, que só nasce ao parar.
    pieces: Option<super::dictation_pieces::Pieces>,
    /// Subida do arquivo inteiro da gravação em pedaços.
    upload: Option<Upload>,
    request: Option<JoinHandle<()>>,
    started: Option<Instant>,
    /// Limite da gravação em curso: o da máquina dela ao começar, ou o que o menu da pílula escolheu depois.
    max_seconds: u64,
    /// Escolhas de limite feitas: só a falha da última volta atrás, e a leitura da configuração em voo não as desfaz.
    limit_writes: u64,
    /// O limite que a máquina tem de fato, enquanto uma escolha ainda não foi salva: é a ele que a falha volta.
    limit_base: Option<u64>,
    /// Uma escolha só vai ao servidor depois da resposta da anterior: a falha da última já sabe o que ficou salvo.
    limit_turn: Arc<tokio::sync::Mutex<()>>,
    /// A gravação que virou pedido parou no limite, de tantos segundos.
    stopped_at: Option<u64>,
    level: f32,
    /// Nível de cada passo da gravação, o mais novo no fim: vira a onda que desliza, como no web.
    bars: std::collections::VecDeque<f32>,
    /// Os ditados que já viraram texto, pelo rascunho em que estão.
    clips: HashMap<SessionKey, ClipDraft>,
    /// Os que saíram com cada mensagem e esperam a resposta do envio dela, na ordem dos envios.
    sent: HashMap<SessionKey, Vec<ClipDraft>>,
    revising: Option<Revising>,
    style: Option<(u64, &'static str)>,
    style_writes: u64,
    style_task: Option<Task<()>>,
    audio: Arc<Mutex<Vec<u8>>>,
    file_name: Option<String>,
    /// Onde o áudio ficou nos anexos da sessão (o `path` do upload ou da resposta). Da lista de recentes, só o nome.
    server_path: Option<String>,
    file_owner: Option<SessionOwner>,
    file_generation: u64,
    cleaning: bool,
    error: Option<String>,
    /// O texto exato que a falha de leitura da configuração pôs em `error`: só ele é limpo quando a leitura deixa de valer.
    config_error: Option<String>,
    /// Erro que veio com o resultado (falha, texto vazio, rascunho mudado): é da sessão de destino e só aparece com ela
    /// aberta. `error` fica para os desta tela (estilo, envio automático).
    result_error: Option<String>,
    hands_free: bool,
    auto_send: bool,
    vad: Vad,
    countdown: Option<Instant>,
    /// Com a voz ligada o ditado silencia o microfone dela; aqui fica como ele estava, para voltar ao fim do ditado.
    voice_hold: Option<bool>,
    /// Campo de resposta de uma pergunta que recebe o texto no lugar do compositor, sem envio automático.
    field: Option<AnyInputState>,
    /// O campo do último ditado que falhou: a falha aparece junto dele, não no compositor da sessão.
    failed_field: Option<AnyInputState>,
    /// A pasta das falas no disco deste computador.
    keep: Option<keep::Keep>,
    /// A fala do ditado em curso no disco.
    kept: Option<Kept>,
    /// O campo em que o ditado começou.
    home: Option<SessionKey>,
    /// As falas sem texto, pelo campo em que esperam.
    waiting: HashMap<SessionKey, voices::Waiting>,
    /// A fala à espera que o pedido em curso repete.
    retrying: Option<u64>,
    /// As que ainda repetem, depois da que está em curso.
    again: std::collections::VecDeque<u64>,
    /// O texto está no campo do Assistente, que só vive na memória: a fala fica até a mensagem sair.
    assistant_spoken: Vec<Clip>,
}

struct SendIntent { owner: Option<SessionOwner>, draft: String, attachments: Vec<String>, steer: bool, queue_only: bool, recipients: Option<(bool, Vec<String>)> }

#[derive(Debug, PartialEq, Eq)]
enum SendPreparation { Ready, Stop, Wait }

impl Dictation {
    /// O ditado começou com a voz ligada: guarda o estado do microfone dela (só o primeiro) e devolve o que aplicar.
    fn hold_voice(&mut self, muted: bool) -> bool { self.voice_hold.get_or_insert(muted); true }
    /// Fim do ditado: o estado que o microfone da voz tinha antes, uma vez só.
    fn release_voice(&mut self) -> Option<bool> { self.voice_hold.take() }
    /// O painel da voz trocou o mudo para `muted`: devolve o que aplicar na chamada agora.
    /// O que o painel escolheu durante o ditado (vale no fim); `None` sem ditado segurando a voz.
    pub(super) fn voice_wanted(&self) -> Option<bool> { self.voice_hold }
    pub(super) fn voice_choice(&mut self, muted: bool) -> bool {
        match &mut self.voice_hold { Some(choice) => { *choice = muted; true } None => muted }
    }

    pub(super) fn clear_config_error(&mut self) {
        if let Some(shown) = self.config_error.take() && self.error.as_ref() == Some(&shown) { self.error = None; }
    }

    fn prepare_send(&mut self, owner: Option<SessionOwner>, draft: String, attachments: Vec<String>,
        steer: bool, recording: bool, transcribing: bool) -> SendPreparation {
        // Enviar de novo é a confirmação que o aviso pedia.
        self.clear_send_warning();
        if !recording && !transcribing {
            // O que espera em outra conversa (a da prévia da aba ou a principal) continua valendo.
            self.pending_send.take_if(|intent| intent.owner == owner);
            return SendPreparation::Ready;
        }
        if self.pending_send.as_ref().is_none_or(|intent| intent.owner != owner) { self.pending_send = Some(SendIntent { owner, draft, attachments, steer, queue_only: false, recipients: None }); }
        self.auto_send = false;
        self.countdown = None;
        if recording { SendPreparation::Stop } else { SendPreparation::Wait }
    }

    fn complete_send(&mut self, owner: &Option<SessionOwner>, draft: &str, attachments: &[String]) -> Option<SendIntent> {
        self.pending_send.take().filter(|intent| &intent.owner == owner && intent.draft == draft && intent.attachments == attachments)
    }
    /// O campo mudou, ou não há mais ditado a esperar: o Enviar desta tela solta na hora, com o aviso, e o próximo já vale para o
    /// texto de agora. Quem põe o ditado no campo retira o pedido antes.
    fn drop_changed_send(&mut self, owner: &Option<SessionOwner>, draft: &str, organizing: bool) -> bool {
        let waits = organizing || self.recording() || self.processing();
        if self.pending_send.take_if(|intent| intent.owner == *owner && (!waits || intent.draft != draft)).is_none() { return false; }
        self.error = Some(tr("dictation_send_changed"));
        true
    }
    fn clear_send_warning(&mut self) {
        let warning = tr("dictation_send_changed");
        for shown in [&mut self.error, &mut self.result_error] { shown.take_if(|shown| *shown == warning); }
    }
    pub(super) fn recording(&self) -> bool { self.recorder.is_some() }
    fn clock(&self) -> PillClock { PillClock { elapsed: self.started.map_or(0, |at| at.elapsed().as_secs()), max: self.max_seconds } }
    pub(super) fn processing(&self) -> bool { self.request.is_some() }
    pub(super) fn send_pending(&self) -> bool { self.pending_send.is_some() }
    /// Abre a subida do arquivo inteiro de uma gravação em pedaços; o id é da gravação, não do pedido.
    fn begin_upload(&mut self) -> (u64, UploadSender) {
        let (tx, done) = tokio::sync::watch::channel(None);
        self.upload = Some(Upload { id: self.seq, done });
        (self.seq, tx)
    }
    /// A subida do arquivo inteiro do ditado em pedaços terminou depois do texto: o caminho serve ao "de novo" e ao
    /// player; a falha aparece como a de hoje, sem tirar o texto.
    pub(super) fn saved(&mut self, id: u64, result: Result<String, Failure>) {
        if let Ok(path) = &result {
            for clip in self.every_clip().filter(|clip| clip.upload == Some(id)) { clip.server_path = Some(path.clone()); }
            for voice in self.waiting.values_mut().flat_map(|waiting| &mut waiting.voices).filter(|voice| voice.upload == Some(id)) { voice.server_path = Some(path.clone()); }
        }
        let kept = self.every_clip().any(|clip| clip.upload == Some(id));
        if self.owner.is_none() || (!kept && self.upload.as_ref().is_none_or(|upload| upload.id != id)) {
            if let Err(error) = &result {
                crate::log_line(&format!("ditado: subida do áudio inteiro falhou depois do texto (status {:?}, código {:?}): {}", error.status, error.code, error.detail));
            }
            return;
        }
        match result {
            Ok(path) => if !kept { self.server_path = Some(path); },
            Err(error) => self.result_error = Some(Hangar::dictation_failure(&error)),
        }
    }
    pub(super) fn cancel_pending_send(&mut self) { self.pending_send = None; }

    fn observe_send_recipients(&mut self, recipients: &Option<(bool, Vec<String>)>) {
        if self.pending_send.as_ref().is_some_and(|intent| &intent.recipients != recipients) {
            self.pending_send = None;
        }
    }

    fn observe_file_owner(&mut self, owner: Option<SessionOwner>) -> u64 {
        if self.file_owner != owner {
            self.pending_send = None;
            // `error` é da tela que ficou para trás; o ditado em curso segue, então só a troca o limpa.
            if self.owner.is_some() { self.error = None; }
            self.file_owner = owner;
            self.file_generation += 1;
        }
        self.file_generation
    }

    /// Guarda o limite na configuração lida de `identity`; devolve o de antes.
    fn keep_limit(&mut self, identity: &str, seconds: u64) -> Option<u64> {
        let (_, selection) = self.organization.as_mut().filter(|(owner, _)| owner == identity)?;
        Some(std::mem::replace(&mut selection.max_seconds, seconds))
    }

    /// Volta ao limite de antes. A gravação que já passou dele fica com o escolhido: voltar a pararia no meio da fala.
    fn restore_limit(&mut self, before: u64, elapsed: u64) {
        if self.recorder.is_some() && elapsed < before { self.max_seconds = before; }
    }

    fn style(&self, connection: u64) -> Option<&'static str> {
        self.style.filter(|(owner, _)| *owner == connection).map(|(_, style)| style)
    }

    /// Saiu da tela do ditado (`owner` é o dono de agora). Com sessão de destino na mesma conexão nada se perde: a
    /// gravação para e vai para ela, e o pedido em voo segue. Sem destino (tela sem sessão) ou com outra conexão, cuja
    /// resposta o filtro de conexão descartaria, cancela.
    fn on_leave(&self, owner: &Option<SessionOwner>, connection: u64) -> OnLeave {
        if self.owner.is_none() || self.owner == *owner { return OnLeave::Keep; }
        if self.target.is_none() || self.owner.as_ref().is_some_and(|(own, ..)| *own != connection) { return OnLeave::Cancel; }
        if self.recorder.is_some() || self.countdown.is_some() { OnLeave::Stop } else { OnLeave::Keep }
    }

    /// Arquivo de áudio vazio tem a frase do web; gravação vazia, a de gravar de novo.
    fn empty_text_error(&self) -> String {
        if self.file_name.is_some() { tr_shared("composer_transcricao_vazia", &[]) } else { tr("dictation_empty_text") }
    }

    /// Nome do áudio nos anexos da sessão: o último pedaço do caminho guardado.
    fn server_file(&self) -> Option<&str> {
        self.server_path.as_deref().and_then(file_of)
    }

    /// O que vai no `?arquivo=` do "de novo": o nome com o transcript de sempre; depois de `/clear` (outra pasta de
    /// anexos), o caminho inteiro, que o backend valida dentro da pasta de anexos do projeto.
    fn saved_for_retry(&self, same_transcript: bool) -> Option<String> {
        if self.target.is_none() { return None; }
        if same_transcript { self.server_file().map(str::to_owned) } else { self.server_path.clone() }
    }

    /// Destino de um áudio dos anexos que volta ao ditado, ou a frase da recusa: conversa ainda carregando, outro
    /// ditado em curso, nenhuma sessão aberta.
    fn saved_audio_target(&self, ready: bool, target: Option<DictationTarget>, filename: &str) -> Result<DictationTarget, String> {
        if !ready { return Err(tr("attach_audio_not_ready").replace("{name}", filename)); }
        if self.recorder.is_some() || self.request.is_some() { return Err(tr_shared("composer_aguarde_transcricao", &[])); }
        target.ok_or_else(|| tr("attach_audio_session_changed"))
    }

    /// Desiste da troca de versão em curso e devolve o ditado que estava antes dela; `false` sem troca.
    fn cancel_revision(&mut self) -> bool {
        let Some(Revising { before: (owner, target, cause), .. }) = self.revising.take() else { return false };
        self.seq += 1;
        if let Some(task) = self.request.take() { task.abort(); }
        self.cleaning = false;
        self.pending_send = None;
        (self.owner, self.target) = (owner, target);
        if cause.is_some() { self.result_error = cause; }
        true
    }

    /// Nada sai do disco aqui: fechar o app também passa por cá.
    fn cancel(&mut self) {
        (self.kept, self.home, self.retrying) = (None, None, None);
        self.field = None;
        self.failed_field = None;
        self.snapshot = None;
        self.snapshot_style = None;
        self.pending_send = None;
        self.seq += 1;
        self.owner = None;
        self.target = None;
        self.recorder = None;
        // Soltar os pedaços aborta os que estão em voo.
        self.pieces = None;
        self.upload = None;
        if let Some(task) = self.request.take() { task.abort(); }
        self.started = None;
        self.level = 0.;
        self.bars.clear();
        self.revising = None;
        self.audio = Default::default();
        self.file_name = None;
        self.server_path = None;
        self.cleaning = false;
        self.error = None;
        self.result_error = None;
        self.hands_free = false;
        self.auto_send = false;
        self.stopped_at = None;
        self.vad = Vad::default();
        self.countdown = None;
    }
}

impl Drop for Dictation { fn drop(&mut self) { self.cancel(); } }

impl Hangar {
    fn dictation_recipients(&self) -> Option<(bool, Vec<String>)> {
        let key = self.selected_key()?;
        let mut peers = self.live_peers(&key.name);
        peers.sort();
        Some((self.group_targets(&key, "").is_some(), peers))
    }
    fn dictation_attachments(&self) -> Vec<String> {
        self.composer_key().and_then(|key| self.attachments.get(&key))
            .map(|items| items.iter().map(|item| item.id.to_string()).collect()).unwrap_or_default()
    }

    pub(super) fn defer_dictation_send(&mut self, steer: bool, queue_only: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut recording = self.dictation.recording();
        // Trecho editado agora mesmo já não espera o organizado.
        self.follow_dictation(cx);
        let organizing = self.dictation_key().is_some_and(|key| self.dictation.organizing(&key));
        let here = self.dictation_here(cx);
        if !here {
            if recording { self.stop_dictation(false, None, cx); }
            recording = false;
        } else if recording && self.dictation.recorder.as_ref().is_some_and(|r| r.pcm.lock().unwrap().len() < 2) {
            self.cancel_dictation();
            recording = false;
        }
        let owner = self.dictation_owner(cx);
        let draft = self.composer.read(cx).value().to_string();
        let attachments = self.dictation_attachments();
        let first_send = !self.send_waits_here(cx);
        let elsewhere = first_send && self.dictation.send_pending();
        let waits = organizing || (here && self.dictation.processing());
        let preparation = self.dictation.prepare_send(owner, draft, attachments, steer, recording, waits);
        if first_send && preparation != SendPreparation::Ready {
            let recipients = self.dictation_recipients();
            if let Some(intent) = self.dictation.pending_send.as_mut() { intent.recipients = recipients; intent.queue_only = queue_only; }
            // Só um Enviar espera por vez: o da outra conversa saiu para este entrar.
            if elsewhere { window.push_notification(Notification::warning(tr("dictation_send_changed")), cx); }
        }
        match preparation {
            SendPreparation::Ready => false,
            SendPreparation::Stop => { self.stop_dictation(false, None, cx); cx.notify(); true }
            SendPreparation::Wait => { cx.notify(); true }
        }
    }
    /// O Enviar que espera é o desta tela.
    pub(super) fn send_waits_here(&self, cx: &App) -> bool {
        self.dictation.pending_send.as_ref().is_some_and(|intent| intent.owner == self.dictation_owner(cx))
    }
    /// O Enviar que esperava, se o texto, os anexos e o destino ainda são os dele.
    fn take_send(&mut self, cx: &App) -> Option<SendIntent> {
        let owner = self.dictation_owner(cx);
        let draft = self.composer.read(cx).value().to_string();
        let attachments = self.dictation_attachments();
        self.dictation.observe_send_recipients(&self.dictation_recipients());
        self.dictation.complete_send(&owner, &draft, &attachments)
    }
    /// Dono do ditado: a sessão aberta ou, sem ela, a tela sem sessão (nome vazio) antes do Enviar.
    pub(super) fn dictation_owner(&self, cx: &App) -> Option<SessionOwner> {
        if self.assistant_dictation() { return Some((self.connection, self.assistant_api()?.identity(), ASSISTANT_OWNER.into())); }
        if self.bench_dictation() { return Some((self.connection, self.api.as_ref()?.identity(), BENCH_OWNER.into())); }
        self.session_owner().or_else(|| {
            if !self.new_chat_screen() || self.opening.is_some() { return None; }
            Some((self.connection, self.new_chat_api(cx)?.identity(), String::new()))
        })
    }

    /// O ditado em curso é o da prévia da aba aberta.
    pub(super) fn dictation_in_tab_preview(&mut self, cx: &mut Context<Self>) -> bool {
        let owner = self.tab_preview_dictation_owner(cx);
        owner.is_some() && self.dictation.owner == owner
    }

    /// Ditado da prévia da aba: o texto entra no compositor dela, com a conversa dela no lugar.
    pub(super) fn in_dictation_slot(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut Self, &mut Context<Self>)) {
        if self.dictation_in_tab_preview(cx) { self.with_tab_preview_slot(cx, action); } else { action(self, cx); }
    }

    /// A sessão do ditado mudou de nome ou de transcript: os pedidos e a gravação em curso seguem com os de agora.
    fn follow_dictation_target(&mut self) {
        let Some(target) = &self.dictation.target else { return };
        let key = match self.dictation_place(target) { Place::Open => self.selected_key(), Place::Away(key) => Some(key), Place::Gone => None };
        let (Some(key), Some(target)) = (key, self.dictation.target.as_mut()) else { return };
        if let Some(home) = &mut self.dictation.home { home.clone_from(&key); }
        if key.name == target.key.name { return; }
        if let Some((_, _, name)) = self.dictation.owner.as_mut().filter(|(_, _, name)| *name == target.key.name) { *name = key.name.clone(); }
        target.key = key;
    }

    pub(super) fn check_dictation_owner(&mut self, cx: &mut Context<Self>) -> u64 {
        self.follow_dictation_target();
        self.return_voices(cx);
        self.follow_waiting();
        self.settle_assistant_speech(cx);
        // Ditado começado na prévia da aba segue dela enquanto ela estiver aberta: a sessão aberta não o corta.
        let owner = match self.tab_preview_dictation_owner(cx) {
            Some(preview) if self.dictation.owner.as_ref() == Some(&preview) => Some(preview),
            _ => self.dictation_owner(cx),
        };
        // O player dos áudios só tem controles na faixa do rascunho deles: fora dela, tocaria sem como parar.
        if self.dictation.file_owner != owner { self.stop_audio("dictation"); }
        let generation = self.dictation.observe_file_owner(owner.clone());
        self.dictation.observe_send_recipients(&self.dictation_recipients());
        match self.dictation.on_leave(&owner, self.connection) {
            OnLeave::Keep => return generation,
            OnLeave::Cancel => { self.dictation.again.clear(); self.shelve_dictation(); }
            OnLeave::Stop => {
                // A contagem do envio automático é da tela que ficou para trás; a gravação vai para a origem.
                self.dictation.countdown = None;
                self.stop_dictation(false, None, cx);
            }
        }
        self.redraw(panes::Area::Bottom, cx);
        generation
    }

    /// O compositor do Assistente está à vista: o ditado é dele, na máquina dona e sem pasta de sessão, como na tela
    /// sem sessão. A prévia de aba desenha uma sessão, então fica de fora.
    fn assistant_dictation(&self) -> bool { !self.in_tab_preview && self.assistant_composing() }

    /// O campo do pedido livre da Bancada está à vista: o ditado é dele, no servidor em que a bancada roda, sem sessão.
    fn bench_dictation(&self) -> bool { !self.in_tab_preview && self.bench_ask_field().is_some() }

    /// Destino do ditado que começa agora: a sessão aberta, com a máquina dela. Tela sem sessão, Assistente ou Bancada: nenhum.
    fn open_dictation_target(&self) -> Option<DictationTarget> {
        if self.assistant_dictation() || self.bench_dictation() { return None; }
        Some(DictationTarget { key: self.selected_key()?, life: self.selected.as_ref()?.lifecycle_id.clone(), api: self.session_api()? })
    }

    /// Lista da máquina `server` que pode dizer que uma sessão acabou: lida e sem erro. A ativa conta com o SSE no ar.
    fn trusted_sessions(&self, server: &str) -> Option<&[SessionInfo]> {
        let key = servers::norm(server);
        if self.is_active_key(&key) { return (self.list_online && self.list_error.is_none()).then_some(self.sessions.as_slice()); }
        self.remote.get(&key).filter(|list| list.loaded && list.error.is_none()).map(|list| list.sessions.as_slice())
    }

    fn dictation_place(&self, target: &DictationTarget) -> Place {
        let open = self.selected.as_ref().filter(|_| self.session_server().as_deref() == Some(target.key.server.as_str()));
        // O subagente fica fora da lista da máquina, e segue vivo.
        let linked = self.linked.of(&target.key.server);
        let list = self.trusted_sessions(&target.key.server).map(|list| if linked.iter().any(|s| s.name == target.key.name) { linked } else { list });
        place(target, open, list)
    }

    /// O ditado é da tela aberta: só então barra, estado e Cancelar aparecem e o texto entra no campo.
    pub(super) fn dictation_here(&self, cx: &App) -> bool {
        match &self.dictation.target {
            Some(target) => self.dictation_place(target) == Place::Open,
            None => self.dictation.owner.is_none() || self.dictation.owner == self.dictation_owner(cx),
        }
    }

    /// Para onde vai o pedido: a sessão de destino, mesmo fora da tela; sem ela, a tela sem sessão de agora.
    fn dictation_request(&self, cx: &App) -> Option<(Api, Option<String>)> {
        match &self.dictation.target {
            Some(target) => Some((target.api.clone(), Some(target.key.name.clone()))),
            None => self.dictation_target(cx),
        }
    }

    /// Nome do áudio para TOCAR pelo servidor, só enquanto o transcript é o do destino: o `GET /uploads/{nome}` lê a
    /// pasta do transcript de agora, que o `/clear` troca.
    fn dictation_saved_file(&self) -> Option<String> {
        let target = self.dictation.target.as_ref()?;
        if self.selected_key().as_ref() != Some(&target.key) { return None; }
        self.dictation.server_file().map(str::to_owned)
    }

    /// Áudio dos anexos que não se pôde ler: sumido (retenção) tem frase própria, o resto é a falha da leitura.
    /// `pub(super)`: a lista de recentes (`app.rs`) usa a mesma frase.
    pub(super) fn saved_audio_failure(error: &Failure) -> String {
        // Do disco desta máquina, arquivo ausente chega sem status (`invalid_response`); do backend, 404.
        if error.status == Some(404) || (error.status.is_none() && error.detail == "invalid_response") { tr("dictation_audio_gone") }
        else { Self::fetch_failure(error) }
    }

    /// Cancelar solta a gravação guardada: o player dela para junto. Trocando a versão de um áudio, só a troca para.
    fn cancel_dictation(&mut self) {
        if self.dictation.cancel_revision() { return; }
        // Quem guarda a fala a tira daqui antes: a que sobrou é a gravação sem som nenhum.
        if let Some(kept) = self.dictation.kept.take() { kept.delete(); }
        self.dictation.cancel();
        self.stop_audio("dictation");
        self.give_voice_mic_back();
    }

    /// Outro ditado começa no lugar do anterior: o Enviar que esperava o organizado não sai mais, e a tela diz.
    fn replace_dictation(&mut self) {
        let waiting = self.dictation.send_pending();
        self.cancel_dictation();
        if waiting { self.dictation.error = Some(tr("dictation_send_changed")); }
    }

    /// Um microfone para dois ouvintes: enquanto ele dita, a voz ligada fica surda, como no silenciar do painel dela.
    fn silence_voice_for_dictation(&mut self) -> bool {
        let Some(call) = &self.voice.call else { return false };
        let before = self.voice.muted;
        self.voice.muted = self.dictation.hold_voice(self.voice.muted);
        call.set_muted(self.voice.muted);
        self.voice.muted != before
    }

    fn give_voice_mic_back(&mut self) -> bool {
        let Some(muted) = self.dictation.release_voice() else { return false };
        if let Some(call) = &self.voice.call {
            let before = self.voice.muted;
            self.voice.muted = muted;
            call.set_muted(muted);
            return self.voice.muted != before;
        }
        false
    }

    fn dictation_ready(&self, cx: &App) -> bool {
        let Some((api,_))=self.dictation_target(cx) else{return false};
        if !self.dictation.organization.as_ref().is_some_and(|(identity,_)|*identity==api.identity()){return false;}
        // A sessão por trás da página do Assistente ou da Bancada não conta: basta a configuração lida da máquina dona.
        if self.assistant_dictation() || self.bench_dictation() { return true; }
        // Retomando, o texto e os áudios da tela já saíram: o que entrasse agora se perderia com eles.
        if self.selected.is_none() { return self.new_chat_screen() && self.opening.is_none() && !(self.reopen.is_some() && self.reopen_sending()); }
        self.selected_key().is_some() && self.chat_online && self.history_installed
    }

    /// Para onde vai o áudio: a sessão aberta, ou a máquina escolhida nos chips da tela sem sessão, sem sessão ainda.
    /// No Assistente, a máquina dona dele, sem sessão.
    fn dictation_target(&self, cx: &App) -> Option<(Api, Option<String>)> {
        if self.assistant_dictation() { return Some((self.assistant_api()?, None)); }
        if self.bench_dictation() { return Some((self.api.clone()?, None)); }
        // Sessão aberta pela porta de convidado: lá a configuração e a transcrição são fora do convite (403).
        if self.selected.as_ref().is_some_and(|s| s.guest_kind.is_some()) { return None; }
        match self.selected_key() {
            Some(key) => Some((self.session_api()?, Some(key.name))),
            None => Some((self.new_chat_api(cx)?, None)),
        }
    }

    /// A mensagem do Assistente saiu, ou a pessoa apagou o texto: a fala dele não é mais precisa.
    fn settle_assistant_speech(&mut self, cx: &App) {
        if self.dictation.assistant_spoken.is_empty() || self.assistant_sending() { return; }
        if !self.assistant.input.as_ref().is_some_and(|input| input.read(cx).value().is_empty()) { return; }
        for voice in self.dictation.assistant_spoken.drain(..) { voice.forget(); }
    }

    pub(super) fn watch_dictation(window: &Window, cx: &mut Context<Self>) {
        Self::find_kept_voices(window, cx);
        let mut style_connection = None;
        cx.observe_self(move |this, cx| {
            this.check_dictation_owner(cx);
            let identity=this.dictation_target(cx).map(|(api,_)|api.identity());
            let current=Some((this.connection,identity.clone()));
            if style_connection != current {
                style_connection = current;
                this.dictation.style_task = None;
                // Sem alvo ninguém relê a configuração: a falha da sessão anterior não pode ficar na faixa.
                if identity.is_none() { this.dictation.clear_config_error(); }
            }
            if identity.is_some() && !this.dictation.organization.as_ref().is_some_and(|(owner,_)|Some(owner)==identity.as_ref()) && this.dictation.style_task.is_none() {
                this.load_dictation_style(cx);
            }
        }).detach();
        let owner = cx.entity().downgrade();
        cx.intercept_keystrokes(move |_, _, cx| {
            let _ = owner.update(cx, |this, cx| this.cancel_dictation_countdown(cx));
        }).detach();
    }

    fn cancel_dictation_countdown(&mut self, cx: &mut Context<Self>) {
        if self.dictation.countdown.take().is_some() {
            self.notify_areas(panes::AreaSet::BOTTOM | panes::AreaSet::DICTATION, cx);
        }
    }

    pub(super) fn load_dictation_style(&mut self, cx: &mut Context<Self>) {
        let Some((api,_)) = self.dictation_target(cx) else { return; };
        let identity=api.identity();
        let (connection, writes) = (self.connection, (self.dictation.style_writes, self.dictation.limit_writes));
        let job = self.runtime.spawn(async move { api.config().await });
        self.dictation.style_task = Some(cx.spawn(async move |this, cx| {
            let result = job.await.unwrap_or_else(|_| Err(Failure::local("invalid_response")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection { return; }
                if this.dictation_target(cx).is_none_or(|(api,_)|api.identity()!=identity){return;}
                // Gravação de estilo ou de limite no meio: a leitura pode estar velha; a tarefa sai e o observador relê.
                if (this.dictation.style_writes, this.dictation.limit_writes) != writes { this.dictation.style_task = None; cx.notify(); return; }
                // Lida ou falha, a transcrição decide o passo do ditado no tour (`transcription_known`).
                this.tour_dirty = true;
                let failed = tr("dictation_config_failed");
                let unknown = tr("dictation_organization_unknown");
                let error = match result.map_err(|error| Self::failure(&error))
                    .and_then(|value| OrganizationSelection::read(&value).map(|selection| (value, selection))
                        .map_err(|mode| unknown.replace("{mode}", &mode))) {
                    Ok((value, selection)) => {
                        this.dictation.organization=Some((identity,selection));
                        this.dictation.clear_config_error();
                        if this.dictation.error.as_deref() == Some(tr("dictation_config_loading").as_str()) { this.dictation.error = None; }
                        if let Some(style) = STYLES.into_iter().find(|style| value.pointer("/campos/ditado_estilo/valor").and_then(Value::as_str) == Some(*style)) {
                            this.dictation.style = Some((connection, style));
                        }
                        cx.notify();
                        return;
                    }
                    Err(error) => error,
                };
                let shown = format!("{failed} ({error})");
                this.dictation.error = Some(shown.clone());
                #[cfg(debug_assertions)]
                if std::env::var_os("HANGAR_NATIVE_PREVIEW").is_some() { return; }
                this.dictation.config_error = Some(shown);
                // Nova leitura só depois de uma pausa: limpar a tarefa na hora faria o observador reler a cada redesenho.
                this.dictation.style_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(15)).await;
                    let _ = this.update(cx, |this, cx| { this.dictation.style_task = None; cx.notify(); });
                }));
                cx.notify();
            });
        }));
    }

    fn set_dictation_style(&mut self, style: &'static str, cx: &mut Context<Self>) {
        if self.dictation.recorder.is_some() || self.dictation.request.is_some() { return; }
        let Some((api,_)) = self.dictation_target(cx) else { return; };
        let identity = api.identity();
        let (connection, before) = (self.connection, self.dictation.style);
        self.dictation.style = Some((connection, style));
        self.dictation.style_writes += 1;
        self.dictation.error = None;
        let mine = self.dictation.style_writes;
        let job = self.runtime.spawn(async move {
            api.server_send(reqwest::Method::POST, &["config"], Some(json!({"ditado_estilo": style})), 8).await
        });
        cx.spawn(async move |this, cx| {
            let result = job.await.unwrap_or_else(|_| Err(Failure::local("invalid_response")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.dictation.style_writes != mine { return; }
                if this.dictation_target(cx).is_none_or(|(api,_)|api.identity()!=identity) { return; }
                if let Err(error) = result {
                    this.dictation.style = before;
                    this.dictation.error = Some(Self::failure(&error));
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    /// O limite escolhido na pílula vale já para a gravação em curso e fica na configuração da máquina dela, que também
    /// decide quanto o servidor espera pela transcrição. Não salvou: volta e avisa.
    fn set_dictation_limit(&mut self, seconds: u64, window: &mut Window, cx: &mut Context<Self>) {
        // O menu aberto não se atualiza: o tempo oferecido pode já ter passado.
        if self.dictation.recorder.is_none() || seconds == self.dictation.max_seconds || seconds <= self.dictation.clock().elapsed { return; }
        let Some((api, _)) = self.dictation_request(cx) else { return };
        let identity = api.identity();
        let before = std::mem::replace(&mut self.dictation.max_seconds, seconds);
        let saved = self.dictation.keep_limit(&identity, seconds).unwrap_or(before);
        self.dictation.limit_base.get_or_insert(saved);
        self.dictation.limit_writes += 1;
        let (mine, seq) = (self.dictation.limit_writes, self.dictation.seq);
        let turn = self.dictation.limit_turn.clone();
        let job = self.runtime.spawn(async move {
            let _turn = turn.lock().await;
            api.server_send(reqwest::Method::POST, &["config"], Some(json!({"dictation_max_minutes": seconds / 60})), 8).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await.unwrap_or_else(|_| Err(Failure::local("invalid_response")));
            let _ = this.update_in(cx, |this, window, cx| {
                let last = this.dictation.limit_writes == mine;
                let Err(error) = result else { this.dictation.limit_base = (!last).then_some(seconds); return };
                if !last { return; }
                let base = this.dictation.limit_base.take().unwrap_or(saved);
                this.dictation.keep_limit(&identity, base);
                if this.dictation.seq == seq { this.dictation.restore_limit(base, this.dictation.clock().elapsed); }
                let minutes = (base / 60).to_string();
                window.push_notification(Notification::error(tr_shared("dictation_limit_save_failed", &[("n", &minutes), ("error", &Self::failure(&error))])), cx);
                this.notify_areas(panes::AreaSet::DICTATION, cx);
            });
        }).detach();
        self.notify_areas(panes::AreaSet::DICTATION, cx);
    }

    /// `None` sem a seleção lida desta máquina: quem grava recusa em vez de mandar sem organizar.
    fn dictation_options(&self, cx: &App)->Option<api::DictationOptions> {
        // No Assistente e na Bancada o modelo, a conta e a geração não são os da sessão escondida atrás da página.
        let session = self.selected.as_ref().filter(|_| !self.assistant_dictation() && !self.bench_dictation());
        self.dictation_selection(cx).map(|selection|selection.options(session))
    }

    /// Lido da configuração da máquina do ditado; `None` antes da leitura. Leitura que falhou ou sem máquina para ler
    /// resolve como falso, para quem espera por ela não ficar preso.
    pub(super) fn transcription_known(&self, cx: &App) -> Option<bool> {
        if let Some(selection) = self.dictation_selection(cx) { return Some(selection.transcription); }
        (self.dictation_target(cx).is_none() || self.dictation.config_error.is_some()).then_some(false)
    }

    fn dictation_selection(&self, cx: &App)->Option<&OrganizationSelection> {
        let identity=self.dictation_target(cx).map(|(api,_)|api.identity());
        self.dictation.organization.as_ref().filter(|(owner,_)|Some(owner)==identity.as_ref()).map(|(_,selection)|selection)
    }

    pub(super) fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_dictation_countdown(cx);
        if self.dictation.request.is_some() { return; }
        if self.dictation.recorder.is_some() {
            self.stop_dictation(false, None, cx);
            match self.dictation.field.clone() {
                Some(field) => field.focus_handle(cx).focus(window, cx),
                None => self.composer.update(cx, |input, cx| input.focus(window, cx)),
            }
            return;
        }
        if self.connection_dialog || (self.settings.is_some() && !self.bench_dictation()) || window.has_active_dialog(cx) { return; }
        if !self.dictation_ready(cx) { return; }
        let Some(options) = self.dictation_options(cx) else {
            // Sem preferências desta máquina ainda: falha anterior já está no aviso, com a causa.
            if self.dictation.error.is_none() { self.dictation.error = Some(tr("dictation_config_loading")); }
            cx.notify();
            return;
        };
        self.replace_dictation();
        self.dictation.snapshot=Some(options);
        self.dictation.snapshot_style=self.dictation.style(self.connection);
        let max_seconds=self.dictation_selection(cx).map_or(5*60,|selection|selection.max_seconds);
        let mut voice_muted_changed = false;
        match Recorder::start() {
            Ok(recorder) => {
                voice_muted_changed = self.silence_voice_for_dictation();
                self.start_clip();
                self.dictation.owner = self.dictation_owner(cx);
                self.dictation.target = self.open_dictation_target();
                self.dictation.home = self.voice_key();
                self.dictation.kept = self.dictation.keep.as_ref().zip(self.dictation.home.as_ref()).map(|(keep, home)| {
                    let life = self.dictation.target.as_ref().and_then(|target| target.life.clone());
                    keep.start(keep::Record::at(home, life), recorder.pcm.clone())
                });
                // Servidor sem a organização no Rust não tem `/dictation/transcribe` nem `relimpar`: arquivo inteiro.
                self.dictation.pieces = self.dictation.snapshot.as_ref().filter(|options| options.rust_capable)
                    .and(self.dictation_request(cx)).map(|(api, _)| super::dictation_pieces::Pieces::new(api));
                self.dictation.hands_free = appearance::get().hands_free;
                self.dictation.recorder = Some(recorder);
                self.dictation.started = Some(Instant::now());
                self.dictation.max_seconds = max_seconds;
                self.tour_event(crate::tour::TourEvent::DictationStarted, cx);
                let seq = self.dictation.seq;
                cx.spawn_in(window, async move |this, cx| {
                    let (mut offered, mut warned) = (false, false);
                    loop {
                        cx.background_executor().timer(Duration::from_millis(55)).await;
                        let keep = this.update_in(cx, |this, window, cx| {
                            if this.dictation.seq != seq { return false; }
                            let Some(recorder) = &mut this.dictation.recorder else { return false; };
                            if recorder.failed() {
                                // Microfone caiu no meio (headset trocado): transcreve o que já foi gravado.
                                if recorder.pcm.lock().unwrap().len() >= 2 {
                                    this.stop_dictation(false, None, cx);
                                } else {
                                    this.cancel_dictation();
                                    window.push_notification(Notification::error(tr("dictation_recorder_error")), cx);
                                }
                                this.redraw(panes::Area::Bottom, cx);
                                return false;
                            }
                            let (level, rms) = recorder.signal();
                            if !warned && this.dictation.kept.as_ref().is_some_and(Kept::failed) {
                                warned = true;
                                window.push_notification(Notification::warning(tr("dictation_not_on_disk")), cx);
                            }
                            if let Some(pieces) = &mut this.dictation.pieces {
                                pieces.feed(recorder.sampled, rms, &recorder.pcm, this.runtime.handle());
                            }
                            this.dictation.level = level;
                            // Teto de 320, o mesmo do web: cobre a faixa inteira numa janela larga.
                            if this.dictation.bars.len() >= 320 { this.dictation.bars.pop_front(); }
                            // RMS ×5 como no web: voz normal fica em 0,05–0,2 e sem ganho a onda mal sai do chão.
                            this.dictation.bars.push_back((rms * 5.).min(1.));
                            if this.dictation.hands_free && this.dictation.vad.step(rms, Instant::now()) {
                                this.stop_dictation(true, None, cx);
                                this.redraw(panes::Area::Bottom, cx);
                                return false;
                            }
                            // A onda da Bancada mora no campo dela, dentro da página.
                            let clock = this.dictation.clock();
                            // A largura da pílula é da raiz: entrar ou sair do "+5 min" a redesenha também.
                            let widened = std::mem::replace(&mut offered, clock.extended().is_some()) != offered;
                            if this.bench_dictation() { this.notify_areas(panes::AreaSet::NONE, cx); }
                            else if widened { this.notify_areas(panes::AreaSet::DICTATION, cx); }
                            else { this.redraw(panes::Area::Dictation, cx); }
                            if clock.elapsed >= clock.max { this.stop_dictation(false, Some(clock.max), cx); }
                            true
                        });
                        if !matches!(keep, Ok(true)) { break; }
                    }
                    // A pílula mora na raiz: quem encerrou a gravação pode ter redesenhado só a própria área.
                    let _ = this.update_in(cx, |this, _, cx| this.notify_areas(panes::AreaSet::BOTTOM | panes::AreaSet::DICTATION, cx));
                }).detach();
            }
            Err(error) => window.push_notification(Notification::error(Self::dictation_failure(&error)), cx),
        }
        let mut areas = panes::AreaSet::BOTTOM | panes::AreaSet::DICTATION;
        if voice_muted_changed {
            areas |= panes::AreaSet::TOP | panes::AreaSet::SIDE;
        }
        self.notify_areas(areas, cx);
    }

    pub(super) fn transcribe_file(&mut self, key: &SessionKey, filename: String, bytes: Vec<u8>, cx: &mut Context<Self>) -> Result<(), String> {
        if bytes.len() as u64 > api::MAX_BYTES { return Err(tr("attach_too_big_named").replace("{name}", &filename)); }
        if !self.dictation_ready(cx) { return Err(tr("attach_audio_not_ready").replace("{name}", &filename)); }
        if self.composer_key().as_ref() != Some(key) { return Err(tr("attach_audio_session_changed")); }
        let Some(owner) = self.dictation_owner(cx) else { return Err(tr("attach_audio_session_changed")); };
        if self.dictation.recorder.is_some() || self.dictation.request.is_some() {
            return Err(tr_shared("composer_aguarde_transcricao", &[]));
        }
        let Some((api, session)) = self.dictation_target(cx) else { return Err(tr("connection_failed")); };
        self.replace_dictation();
        self.dictation.owner = Some(owner);
        self.dictation.target = self.open_dictation_target();
        self.dictation.file_name = Some(filename.clone());
        *self.dictation.audio.lock().unwrap() = bytes.clone();
        let (tx, connection, seq) = (self.tx.clone(), self.connection, self.dictation.seq);
        self.dictation.request = Some(self.runtime.spawn(async move {
            let result = api.transcribe(session.as_deref(), &filename, bytes, false, None).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Dictation(seq, None, result) }).await;
        }));
        cx.notify();
        Ok(())
    }

    /// Áudio dos anexos da sessão aberta de volta ao ditado: o servidor transcreve o arquivo que já tem (`?arquivo=`),
    /// nada desce nem sobe de novo.
    pub(super) fn dictate_upload(&mut self, filename: String, cx: &mut Context<Self>) -> Result<(), String> {
        let target = self.dictation.saved_audio_target(self.dictation_ready(cx), self.open_dictation_target(), &filename)?;
        let options = self.dictation_options(cx).ok_or_else(|| self.dictation.error.clone().unwrap_or_else(|| tr("dictation_config_loading")))?;
        self.replace_dictation();
        self.dictation.snapshot=Some(options);
        self.dictation.snapshot_style=self.dictation.style(self.connection);
        self.dictation.owner = self.dictation_owner(cx);
        self.dictation.file_name = Some(filename.clone());
        self.dictation.server_path = Some(filename.clone());
        let (api, name) = (target.api.clone(), target.key.name.clone());
        self.dictation.target = Some(target);
        let (tx, connection, seq) = (self.tx.clone(), self.connection, self.dictation.seq);
        let style = self.dictation.snapshot_style;
        let options = self.dictation.snapshot.clone().unwrap_or_default();
        self.dictation.request = Some(self.runtime.spawn(async move {
            let result = api.dictate_saved(&name, &filename, style, &options).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Dictation(seq, None, result) }).await;
        }));
        cx.notify();
        Ok(())
    }

    /// `at_limit`: parou sozinha no limite, de tantos segundos.
    fn stop_dictation(&mut self, silence: bool, at_limit: Option<u64>, cx: &mut Context<Self>) {
        let Some(recorder) = self.dictation.recorder.take() else { return; };
        let pieces = self.dictation.pieces.take();
        let stopped = Instant::now();
        if self.give_voice_mic_back() {
            self.redraw(panes::Area::Top, cx);
            self.redraw(panes::Area::Side, cx);
        }
        // O fluxo de áudio não troca de thread; soltá-lo e montar o WAV é rápido o bastante para a tela.
        let audio = recorder.finish();
        let stop_to_file = stopped.elapsed();
        if let Some(kept) = &self.dictation.kept { kept.finish(); }
        // Já aqui, e não na tarefa: cancelada antes da primeira volta, ela levaria a fala junto.
        if let Ok(bytes) = &audio { *self.dictation.audio.lock().unwrap() = bytes.clone(); }
        else if let Some(kept) = self.dictation.kept.take() { kept.delete(); }
        let Some((api, session)) = self.dictation_request(cx) else { self.shelve_dictation(); return; };
        self.dictation.auto_send = silence && self.dictation.hands_free;
        self.dictation.stopped_at = at_limit;
        let style = self.dictation.snapshot_style;
        let options=self.dictation.snapshot.clone().unwrap_or_default();
        // Com sessão de destino, o áudio entra nos anexos dela antes de transcrever: a falha não o perde e o "de novo"
        // não reenvia. A tela sem sessão não tem pasta e segue no `/transcribe` com corpo.
        let uploads = self.dictation.target.as_ref().map(|target| self.uploads_for(&target.key));
        let (tx, connection, seq) = (self.tx.clone(), self.connection, self.dictation.seq);
        // O cru entra antes do organizado só no rascunho: o campo de uma pergunta não guarda trecho para trocar depois.
        let raw_first = options.mode != "none" && style.is_some() && self.dictation.field.is_none();
        // Gravação cortada durante a fala: só falta o fim. `None` = nenhum corte, o caminho de sempre.
        let jobs = match (&audio, pieces) { (Ok(bytes), Some(pieces)) => pieces.finish(&bytes[44..], self.runtime.handle(), raw_first), _ => None };
        // Mesma condição do `whole_file`: com sessão, a subida à parte é desta gravação.
        let upload_slot = (jobs.is_some() && session.is_some() && uploads.is_some()).then(|| self.dictation.begin_upload());
        // Fora da tarefa: abortada antes da primeira volta, o relógio vai junto e grava o cancelamento. Com pedaços a
        // subida não segura o texto e não entra na medida.
        let mut timing = ClientTiming::new(stopped, stop_to_file, jobs.is_none() && session.is_some() && uploads.is_some(), crate::log_line);
        self.dictation.request = Some(self.runtime.spawn(async move {
            let reply = |payload| { let tx = tx.clone(); async move { let _ = tx.send(Envelope { connection, selection: None, payload }).await; } };
            let (path, result) = match audio {
                Ok(bytes) => {
                    match (jobs, session, uploads) {
                        (Some(jobs), session, uploads) => {
                            // O texto não espera a subida: pela rede ela começa depois dele, e o caminho chega por último.
                            let (upload, body) = whole_file(session.clone(), uploads, bytes);
                            let upload = upload.zip(upload_slot).map(|((name, uploads, bytes), (id, done))| {
                                let api = api.clone();
                                (id, whole_upload(matches!(uploads, disk::Uploads::Local { .. }), async move {
                                    let saved = upload_dictation(api, uploads, name, bytes).await;
                                    // O "de novo" pedido antes do fim espera por aqui em vez de subir outra vez.
                                    done.send_replace(Some(saved.clone()));
                                    saved
                                }))
                            });
                            let count = jobs.iter().flatten().count();
                            let mut waited = Duration::ZERO;
                            let organized = organize_pieces(&api, jobs, session.as_deref(), style, &options, |raw| {
                                waited = timing.stopped.elapsed();
                                let sent = raw_first.then(|| reply(Payload::DictationRaw(seq, raw)));
                                async move { if let Some(sent) = sent { sent.await; } }
                            }).await;
                            match organized {
                                Ok((value, failed)) => {
                                    timing.path = format!(" path=pieces pieces={count} last_piece_wait_ms={} organize_ms={}",
                                        waited.as_millis(), timing.stopped.elapsed().saturating_sub(waited).as_millis());
                                    if let Some(error) = failed {
                                        // A resposta HTTP pode citar o texto enviado: dela só o status e o código vão ao log.
                                        crate::log_line(&format!("ditado: a organização falhou e ficou o cru (status {:?}, código {:?}){}", error.status, error.code,
                                            if error.status.is_none() { format!(": {}", error.detail) } else { String::new() }));
                                        timing.warning = Some("organization_failed");
                                    }
                                    timing.finish(None);
                                    reply(if raw_first { Payload::DictationOrganized(seq, value) } else { Payload::Dictation(seq, None, Ok(value)) }).await;
                                    if let Some((id, upload)) = upload {
                                        let saved = upload.await;
                                        reply(Payload::DictationSaved(id, saved)).await;
                                    }
                                    return;
                                }
                                // Pedaço que falhou ou estilo desconhecido: o caminho de sempre, com o arquivo inteiro.
                                Err(error) => {
                                    crate::log_line(&format!("ditado: pedaços voltaram ao arquivo inteiro (status {:?}, código {:?}): {}", error.status, error.code, error.detail));
                                    timing.path = " path=pieces_fallback".into();
                                    match (session, upload, body) {
                                        (Some(name), Some((_, upload)), _) => {
                                            let saved = upload.await;
                                            timing.uploaded();
                                            transcribe_uploaded(api, name, saved, style, options).await
                                        }
                                        (session, _, Some(bytes)) => (None, api.dictate(session.as_deref(), "ditado.wav", bytes, style, &options).await),
                                        // Subida só existe com sessão (`whole_file`): sem corpo e sem ela não há o que mandar.
                                        _ => (None, Err(Failure::local("invalid_response"))),
                                    }
                                }
                            }
                        }
                        (None, Some(name), Some(uploads)) => upload_and_transcribe(api, uploads, name, bytes, style, options, || timing.uploaded()).await,
                        (None, session, _) => (None, api.dictate(session.as_deref(), "ditado.wav", bytes, style,&options).await),
                    }
                }
                Err(error) => (None, Err(error)),
            };
            // ponytail: o total vai até a resposta chegar ao app, não até o texto entrar no campo (salto de canal, ~ms).
            timing.finish(result.as_ref().err());
            reply(Payload::Dictation(seq, path, result)).await;
        }));
        cx.notify();
    }

    fn start_dictation_countdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let deadline = Instant::now() + COUNTDOWN;
        let seq = self.dictation.seq;
        self.dictation.countdown = Some(deadline);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let keep = this.update_in(cx, |this, window, cx| {
                    if this.dictation.seq != seq || this.dictation.countdown != Some(deadline)
                        || this.dictation.owner.is_none() || this.dictation.owner != this.dictation_owner(cx) { return false; }
                    if Instant::now() < deadline {
                        this.notify_areas(panes::AreaSet::BOTTOM | panes::AreaSet::DICTATION, cx);
                        return true;
                    }
                    this.dictation.countdown = None;
                    let key = this.selected_key();
                    let mut submitted = false;
                    // Sem sessão, enviar é criar: deu certo quando a abertura começou.
                    if this.selected.is_none() {
                        let view = this.new_chat.clone().filter(|_| this.reopen.is_none());
                        // Com a branch presa, o envio escolheria a pasta sozinho: isso fica para um toque da pessoa.
                        if !view.as_ref().is_some_and(|view| view.read(cx).holds_branch(cx)) {
                            submitted = true;
                            this.submit(false, false, window, cx);
                        }
                        // Guardado à espera das opções também conta: ele sai sozinho.
                        if this.opening.is_none() && !view.is_some_and(|view| view.read(cx).send_pending()) { this.dictation.error = Some(tr("dictation_auto_send_failed")); }
                    } else if !this.can_send() || key.as_ref().is_none_or(|key| this.delivery.pending(key)
                        || this.uploading.contains_key(key) || this.attachments.get(key).is_some_and(|files| !files.is_empty())) {
                        this.dictation.error = Some(tr("dictation_auto_send_failed"));
                    } else {
                        submitted = true;
                        this.submit(false, false, window, cx);
                        if key.as_ref().is_some_and(|key| !this.delivery.pending(key)) {
                            this.dictation.error = Some(tr("dictation_auto_send_failed"));
                        }
                    }
                    if submitted {
                        this.notify_all(cx);
                    } else {
                        this.notify_areas(panes::AreaSet::BOTTOM | panes::AreaSet::DICTATION, cx);
                    }
                    false
                });
                if !matches!(keep, Ok(true)) { break; }
            }
        }).detach();
        self.notify_areas(panes::AreaSet::BOTTOM | panes::AreaSet::DICTATION, cx);
    }

    /// "De novo" do ditado que não virou texto.
    fn retry_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation.request.is_some() || self.dictation.recorder.is_some()
            || self.dictation.owner.is_none() || !self.dictation_here(cx) { return; }
        (self.dictation.error, self.dictation.result_error) = (None, None);
        self.send_again(cx);
    }

    fn send_again(&mut self, cx: &mut Context<Self>) {
        let Some((api, session)) = self.dictation_request(cx) else { return; };
        let audio = self.dictation.audio.lock().unwrap().clone();
        // Nome guardado com o mesmo transcript; depois de `/clear`, o caminho inteiro (outra pasta de anexos).
        let same_transcript = self.dictation.target.as_ref().is_some_and(|target| self.selected_key().as_ref() == Some(&target.key));
        let saved = self.dictation.saved_for_retry(same_transcript);
        // Upload que falhou na primeira vez: a gravação sobe de novo antes de transcrever.
        let uploads = self.dictation.target.as_ref().map(|target| self.uploads_for(&target.key));
        // Gravação em pedaços com a subida ainda em voo: espera por ela em vez de mandar o áudio outra vez.
        let pending = self.dictation.upload.as_ref().map(|upload| upload.done.clone());
        if audio.is_empty() && saved.is_none() { return; }
        self.dictation.seq += 1;
        let clean = self.dictation.file_name.is_none();
        let filename = self.dictation.file_name.clone().unwrap_or_else(|| "ditado.wav".into());
        let recording_style = if clean { self.dictation.snapshot_style } else { None };
        let options=self.dictation.snapshot.clone().unwrap_or_default();
        let (tx, connection, seq) = (self.tx.clone(), self.connection, self.dictation.seq);
        self.dictation.request = Some(self.runtime.spawn(async move {
            // O anexo que a retenção já apagou não é perda: a fala está aqui e sobe de novo.
            let gone = |result: &Result<Value, Failure>| clean && !audio.is_empty() && result.as_ref().is_err_and(|error| error.status == Some(404));
            let from_saved = match (saved, session.as_deref()) {
                (Some(file), Some(name)) => Some(if clean{api.dictate_saved(name,&file,recording_style,&options).await}else{api.transcribe_saved(name,&file,false,None).await}),
                _ => None,
            };
            let (path, result) = if let Some(result) = from_saved.filter(|result| !gone(result)) {
                (None, result)
            } else if let (true, Some(name), Some(uploads)) = (clean, session.clone(), uploads) {
                let saved = uploaded_or_upload(pending, upload_dictation(api.clone(), uploads, name.clone(), audio.clone())).await;
                match saved {
                    // Sem espaço para o anexo, o texto ainda sai: o áudio vai no pedido e não é gravado lá.
                    Err(error) if !voices::unanswered(&error) => (None, api.dictate(None, &filename, audio, recording_style, &options).await),
                    saved => transcribe_uploaded(api, name, saved, recording_style, options).await,
                }
            } else { (None, if clean{api.dictate(session.as_deref(),&filename,audio,recording_style,&options).await}else{api.transcribe(session.as_deref(),&filename,audio,false,None).await}) };
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Dictation(seq, path, result) }).await;
        }));
        cx.notify();
    }

    /// O cru ditado, com a organização ainda em curso: entra já, e o organizado troca só o trecho dele (`receive_organized`).
    pub(super) fn receive_raw(&mut self, seq: u64, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation.seq != seq { return; }
        // O texto na tela não é de rascunho nenhum (mensagem da fila em edição): sem trecho para trocar, espera o organizado.
        if self.dictation_here(cx) && self.dictation_key().is_none() { return; }
        self.receive_dictation(seq, None, Ok(value), true, window, cx);
    }

    /// `organizing`: o texto é o cru, e o organizado dele ainda vem.
    pub(super) fn receive_dictation(&mut self, seq: u64, path: Option<String>, result: Result<Value, Failure>, organizing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation.seq != seq || self.dictation.owner.is_none() { return; }
        let place = match &self.dictation.target {
            Some(target) => self.dictation_place(target),
            // Tela sem sessão: o resultado só vale nela, como antes.
            None if self.dictation.owner == self.dictation_owner(cx) => Place::Open,
            None => return,
        };
        let spoken = result.as_ref().ok().and_then(|value| value.get("text")).and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());
        if self.dictation.revising.is_none() {
            // O áudio está nos anexos da sessão (upload deste pedido ou `path` da resposta): ouvir e transcrever de novo
            // sem reenviar.
            let saved = path.or_else(|| result.as_ref().ok().and_then(|value| value.get("path")).and_then(Value::as_str).map(str::to_owned));
            if saved.is_some() { self.dictation.server_path = saved; }
            if !spoken && self.keep_failed(&place, &result, window, cx) { return; }
            if spoken && let Some(id) = self.dictation.retrying.take() { self.dictation.spoken_voice(id); }
        }
        let auto_send = std::mem::take(&mut self.dictation.auto_send);
        let here = matches!(&place, Place::Open);
        // O Enviar que espera pode ser o de outro rascunho, ainda organizando.
        let requested_send = here && self.send_waits_here(cx);
        let pending_send = if requested_send { self.take_send(cx) } else { None };
        let revising = self.dictation.revising.take();
        self.dictation.request = None;
        self.dictation.started = None;
        self.dictation.level = 0.;
        self.dictation.bars.clear();
        let failure_text = if std::mem::take(&mut self.dictation.cleaning) { organization_failure } else { Self::dictation_failure };
        // O aviso do Enviar cancelado fica até a pessoa enviar; só a falha deste ditado passa na frente.
        let warning = tr("dictation_send_changed");
        self.dictation.error.take_if(|error| (here && !spoken) || *error != warning);
        let late = self.dictation.result_error.take();
        let mut cause = None;
        if let Some(Revising { id, before: (owner, target, failed) }) = revising {
            (self.dictation.owner, self.dictation.target) = (owner, target);
            cause = failed.or(late);
            // Conversa fechada: não há mais rascunho para a versão entrar.
            let key = match place { Place::Open => self.dictation_key(), Place::Away(key) => Some(key), Place::Gone => None };
            if let Some(key) = key { self.finish_version(key, id, here, result, window, cx); }
        } else {
            match place {
                Place::Open => self.receive_dictation_here(result, failure_text, auto_send && !requested_send, organizing, window, cx),
                Place::Away(key) => self.receive_dictation_away(key, result, failure_text, organizing, window, cx),
                Place::Gone => {
                    let name = self.dictation.target.as_ref().map(|target| target.key.name.clone()).unwrap_or_default();
                    window.push_notification(Notification::warning(tr("dictation_target_gone").replace("{session}", &name)), cx);
                    if spoken {
                        // O texto e a fala vão para a nova conversa: a sessão deles não existe mais.
                        self.dictation.field = None;
                        let key = super::create::new_chat_key();
                        if self.dictation_key().as_ref() == Some(&key) { self.receive_dictation_here(result, failure_text, false, organizing, window, cx); }
                        else { self.receive_dictation_away(key, result, failure_text, organizing, window, cx); }
                    }
                    self.cancel_dictation();
                }
            }
        }
        if here && spoken && self.dictation.result_error.is_none() {
            if let Some(intent) = pending_send {
                // O texto completo passa novamente pela confirmação de comandos destrutivos.
                // O Ctrl+Enter do primeiro clique (só fila) vale também depois do ditado.
                self.submit_as(intent.steer, false, intent.queue_only, window, cx);
            } else if requested_send {
                self.dictation.result_error = Some(tr("dictation_send_changed"));
            }
        }
        // Depois do envio, que um erro antigo seguraria: o motivo do ditado que falhou volta com o "De novo" dele.
        if let Some(cause) = cause && let Some(now) = self.dictation.result_error.replace(cause) { self.dictation.error = Some(now); }
        self.next_voice(cx);
        cx.notify();
    }

    /// Microfone do campo de resposta de uma pergunta: o mesmo ditado, com o texto indo para `field`.
    pub(super) fn toggle_field_dictation(&mut self, field: AnyInputState, window: &mut Window, cx: &mut Context<Self>) {
        let recording = self.dictation.recorder.is_some();
        self.toggle_dictation(window, cx);
        if !recording && self.dictation.recorder.is_some() { self.dictation.field = Some(field); }
        cx.notify();
    }

    /// O ditado em curso grava para este campo de pergunta.
    pub(super) fn dictating_into(&self, field: &AnyInputState) -> bool {
        self.dictation.recorder.is_some() && self.dictation.field.as_ref() == Some(field)
    }

    /// O microfone de um campo fora do compositor (o do Assistente): o mesmo botão, desenhado pelo estado do ditado dele.
    pub(super) fn field_mic(&self, field: &AnyInputState, cx: &App) -> FieldMic {
        let mine = self.dictation.field.as_ref() == Some(field);
        let recording = mine && self.dictation.recorder.is_some();
        let transcribing = mine && self.dictation.request.is_some();
        // Gravando ou transcrevendo para outro lugar, este espera: um microfone só.
        let elsewhere = !mine && (self.dictation.recorder.is_some() || self.dictation.request.is_some());
        let ready = self.dictation_ready(cx);
        // A configuração que não se leu deixa o microfone desligado: a causa aparece aqui, já que a faixa do ditado não.
        let error = (self.dictation.failed_field.as_ref() == Some(field)).then(|| self.dictation.result_error.clone()).flatten()
            .or_else(|| self.dictation.config_error.clone().filter(|_| !ready && !elsewhere));
        FieldMic { recording, transcribing, ready: recording || (!elsewhere && !transcribing && ready), error }
    }

    /// Há quantos segundos este campo grava e a onda da voz, da mais velha para a mais nova; `None` sem gravação nele.
    pub(super) fn field_wave(&self, field: &AnyInputState) -> Option<(u64, Vec<f32>)> {
        self.dictating_into(field).then(|| (self.dictation.started.map_or(0, |at| at.elapsed().as_secs()), self.dictation.bars.iter().copied().collect()))
    }

    /// O Cancelar do campo: a gravação dele sai sem virar texto. `false` quando não há gravação nele.
    pub(super) fn cancel_field_dictation(&mut self, field: &AnyInputState, cx: &mut Context<Self>) -> bool {
        if !self.dictating_into(field) { return false; }
        self.discard_dictation(cx);
        cx.notify();
        true
    }

    /// Texto do ditado no fim do campo da pergunta. `set_value` não avisa mudança: quem marca a pergunta como escrita é
    /// quem chama.
    fn insert_into_field(field: &AnyInputState, text: &str, window: &mut Window, cx: &mut App) {
        let join = |current: String| if current.trim().is_empty() { text.to_owned() } else { format!("{} {text}", current.trim_end()) };
        match field {
            AnyInputState::Input(input) => input.update(cx, |input, cx| { let next = join(input.value().to_string()); input.set_value(next, window, cx); }),
            AnyInputState::Textarea(input) => input.update(cx, |input, cx| { let next = join(input.value().to_string()); input.set_value(next, window, cx); }),
            _ => {}
        }
    }

    /// A sessão do ditado está aberta: o texto entra no cursor, como sempre foi.
    fn receive_dictation_here(&mut self, result: Result<Value, Failure>, failure_text: fn(&Failure) -> String, auto_send: bool, organizing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.dictation.field.take() {
            match result {
                Ok(value) => {
                    let text = value.get("text").and_then(Value::as_str).unwrap_or("").trim().to_owned();
                    if text.is_empty() {
                        self.dictation.result_error = Some(self.dictation.empty_text_error());
                        self.dictation.failed_field = Some(field);
                        return;
                    }
                    Self::insert_into_field(&field, &text, window, cx);
                    // Virou texto: sair da tela não a devolve como fala à espera.
                    self.dictation.home = None;
                    if let Some(kept) = self.dictation.kept.take() {
                        // O pedido da Bancada é salvo no servidor, e a resposta de uma pergunta tem a fala nos anexos da sessão.
                        if self.assistant_dictation_field().as_ref() == Some(&field) {
                            let audio = self.dictation.audio.lock().unwrap().clone();
                            self.dictation.assistant_spoken.push(Clip::found(self.dictation.seq, audio, kept, false).written(value.clone()));
                        } else { kept.delete(); }
                    }
                    self.mark_ask_input_written(&field, cx);
                    self.bench_ask_written(&field, cx);
                    field.focus_handle(cx).focus(window, cx);
                    // Organização que falhou deixa o texto cru: a causa aparece, como no compositor.
                    if let Some(warning) = organization_warning(&value) { window.push_notification(Notification::warning(warning), cx); }
                }
                Err(error) => {
                    self.dictation.result_error = Some(Self::dictation_failure(&error));
                    self.dictation.failed_field = Some(field);
                }
            }
            return;
        }
        match result {
            Ok(value) => {
                let text = value.get("text").and_then(Value::as_str).unwrap_or("").trim();
                if text.is_empty() {
                    self.dictation.result_error = Some(self.dictation.empty_text_error());
                } else {
                    let draft_still_empty = self.composer.read(cx).value().trim().is_empty()
                        && self.composer_key().is_some_and(|key| self.attachments.get(&key).is_none_or(Vec::is_empty) && !self.dictation.sendable(&key));
                    let (draft, at) = { let input = self.composer.read(cx); (input.value().to_string(), input.selected_range()) };
                    let warning = value.get("aviso").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
                    let shown = organization_warning(&value);
                    let key = self.dictation_key();
                    let splice = self.dictation.keep_clip(key, &draft, at, value, organizing);
                    self.splice_composer(splice, window, cx);
                    self.release_audio();
                    if let Some(shown) = shown { window.push_notification(Notification::warning(shown), cx); }
                    if auto_send && draft_still_empty && !warning {
                        // A contagem só começa com o organizado no campo.
                        if organizing { self.dictation.auto_send = true; } else { self.start_dictation_countdown(window, cx); }
                    }
                }
            }
            Err(error) => self.dictation.result_error = Some(failure_text(&error)),
        }
    }

    /// A sessão do ditado está fora da tela: o texto vai para o fim do rascunho dela, sem envio automático, e a falha
    /// fica guardada para aparecer na volta.
    fn receive_dictation_away(&mut self, key: SessionKey, result: Result<Value, Failure>, failure_text: fn(&Failure) -> String, organizing: bool, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(value) => {
                let text = value.get("text").and_then(Value::as_str).unwrap_or("").trim();
                if text.is_empty() {
                    let message = self.dictation.empty_text_error();
                    window.push_notification(Notification::warning(tr("dictation_empty_away")
                        .replace("{session}", &key.name).replace("{error}", &message)), cx);
                    self.dictation.result_error = Some(message);
                    return;
                }
                let shown = organization_warning(&value);
                let draft = self.drafts.get(&key).cloned().unwrap_or_default();
                self.dictation.keep_clip(Some(key.clone()), &draft, draft.len()..draft.len(), value, organizing);
                // Voltando à sessão o campo mostra este rascunho, com o áudio na faixa dela.
                let next = self.dictation.clips.get(&key).map_or(draft, |clips| clips.field.text.clone());
                self.drafts.insert(key, next);
                self.release_audio();
                if let Some(shown) = shown { window.push_notification(Notification::warning(shown), cx); }
            }
            Err(error) => {
                let message = failure_text(&error);
                // A frase já traz o ponto final dela: "{error}." sairia com dois.
                window.push_notification(Notification::error(tr("dictation_failed_away")
                    .replace("{session}", &key.name).replace("{error}", message.trim_end_matches('.'))), cx);
                self.dictation.result_error = Some(message);
            }
        }
    }

    /// Esc descarta a gravação: a pílula não tem botão. Quem chama vem depois de tudo que o Esc fecha e antes de interromper.
    pub(super) fn escape_dictation(&mut self, cx: &mut Context<Self>) -> bool {
        if self.dictation.recorder.is_none() { return false; }
        self.discard_dictation(cx);
        true
    }

    /// A pílula da gravação centrada acima do Composer: o rodapé da janela pode ser das abas. Sem Composer na tela, vai ao
    /// rodapé.
    pub(super) fn render_dictation_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Na Bancada a onda aparece no próprio campo.
        if self.dictation.recorder.is_none() || self.bench_dictation() { return None; }
        let beside = self.subagent_beside() && self.dictation_in_tab_preview(cx);
        let pill = self.pane_element(panes::Area::Dictation, StyleRefinement::default()
            .w(px(PILL_WIDTH + if self.dictation.clock().extended().is_some() { PILL_MORE_WIDTH } else { 0. })).h(px(PILL_HEIGHT)));
        // Com mensagens na fila, acima do painel dela.
        let anchor = || popup::anchor_bounds(crate::tour::anchors::COMPOSER).map(|composer| {
            let top = popup::anchor_bounds(crate::tour::anchors::QUEUE_PANEL).map_or(composer.origin.y, |queue| queue.origin.y.min(composer.origin.y));
            gpui::Bounds::new(gpui::point(composer.origin.x, top), composer.size)
        });
        let composer = if beside { self.with_tab_preview_slot(cx, |_, _| anchor()).flatten() } else { anchor() };
        let place = match composer {
            Some(composer) => div().absolute().left(composer.origin.x).w(composer.size.width).top(composer.origin.y - px(PILL_HEIGHT + PILL_GAP)),
            None => div().absolute().left_0().right_0().bottom(px(PILL_GAP)),
        };
        Some(place.flex().justify_center().child(div().flex_shrink_0().occlude().child(pill)).into_any_element())
    }

    pub(super) fn render_dictation_pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let clock = self.dictation.clock();
        let this = cx.entity().downgrade();
        let limit = limit_button(clock, cx).dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
            clock.choices().into_iter().fold(super::sidebar::menu_style(menu).label(tr("voice_dictation_max")), |menu, seconds| {
                let this = this.clone();
                menu.item(PopupMenuItem::new(minutes_label(seconds)).checked(seconds == clock.max).on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.set_dictation_limit(seconds, window, cx));
                }))
            })
        });
        let more = clock.extended().map(|seconds| clips::action("dictation-limit-more", theme::warning().opacity(0.22), theme::warning_text(), None,
            format!("+{}", minutes_label(seconds - clock.max)), cx)
            .on_click(cx.listener(move |this, _, window, cx| this.set_dictation_limit(seconds, window, cx))).into_any_element());
        recording_pill(self.dictation.level, &self.dictation.bars, PILL_BARS, Some(clock), std::iter::once(limit.into_any_element()).chain(more).collect())
    }

    /// O microfone, a pílula do estilo (ao lado dele, como no web) e a faixa de estado do ditado, só quando há o que mostrar.
    pub(super) fn render_dictation(&self, readable: bool, short: bool, cx: &mut Context<Self>) -> (Button, Option<AnyElement>, Option<AnyElement>) {
        let here = self.dictation_here(cx);
        let recording = self.dictation.recorder.is_some();
        let in_flight = self.dictation.request.is_some();
        let transcribing = here && in_flight;
        // Um microfone só: com a transcrição de outra sessão em voo, este espera também.
        let elsewhere = in_flight && !here;
        let label = tr(if recording { "dictation_stop" } else if transcribing { "dictation_working" }
            else if elsewhere { "dictation_busy_elsewhere" } else { "dictation_start" });
        let mic = if recording { stop_button() } else { super::composer_mic(label.clone(), cx) };
        let mic = mic.accessibility_label(label.clone())
            .disabled(in_flight || (!recording && (!readable || !self.dictation_ready(cx))))
            .loading(transcribing)
            .tooltip(format!("{label} · {}", tr("dictation_shortcut")))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx)));
        let owner = here && self.dictation.owner.is_some();
        let style = self.dictation.style(self.connection).unwrap_or("prosa");
        // Só para o desenho: sem seleção lida o microfone já está desligado (`dictation_ready`).
        let options=if recording||in_flight {self.dictation.snapshot.clone()}else{None}.or_else(||self.dictation_options(cx));
        // Sem preferências lidas não há modo conhecido: nenhuma das duas pílulas aparece.
        let organized=options.map(|options|options.mode!="none");
        let entity = cx.entity().downgrade();
        // Gravando, some: trocar no meio não muda nada (o backend lê o estilo no fim) e o espaço é do botão de parar.
        let pill = (!recording&&organized==Some(true)).then(|| (if self.selected.is_some() {
                // Conversa nova: rótulo e valor, "Ditado: só limpar", como os outros seletores com borda.
                let value = style_label(style);
                let value = value.chars().next().map(|c| c.to_lowercase().chain(value.chars().skip(1)).collect()).unwrap_or(value);
                super::beta_pill("dictation-style", "", (!short).then(|| tr("beta_dictation_label")), value, None, cx)
            } else { super::menu_pill("dictation-style", style_label(style), false, cx) })
            .tooltip(tr("dictation_style")).accessibility_label(format!("{}: {}", tr("dictation_style"), style_label(style)))
            .disabled(in_flight || !readable)
            .dropdown_menu(move |menu, _, cx| {
                let _ = entity.update(cx, |this, cx| this.load_dictation_style(cx));
                STYLES.into_iter().fold(menu, |menu, next| {
                    let entity = entity.clone();
                    menu.item(PopupMenuItem::element(move |_, _| div().flex().flex_col().gap_1().max_w(px(320.))
                        .child(style_label(next)).child(div().text_xs().text_color(theme::muted()).whitespace_normal()
                            .child(tr(&format!("voice_style_{next}_hint")))))
                    .checked(next == style).on_click(move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| this.set_dictation_style(next, cx));
                    }))
                })
            }).into_any_element()).or_else(||(!recording&&organized==Some(false)).then(||chrome::pill_button("dictation-no-organization",cx)
                .child(tr("voice_organization_none")).tooltip(tr("voice_organization_none_hint")).disabled(in_flight)
                .on_click(cx.listener(|this,_,window,cx|this.open_settings(settings::Page::Voice,window,cx))).into_any_element()));
        let has_audio = !self.dictation.audio.lock().unwrap().is_empty();
        let playable = has_audio || self.dictation_saved_file().is_some();
        let again = owner && self.dictation.revising.is_none() && self.dictation.retrying.is_none() && (has_audio || (self.dictation.target.is_some() && self.dictation.server_path.is_some()));
        // O ditado que ainda não virou texto; os que viraram estão na faixa dos áudios.
        let controls = again.then(|| div().flex().flex_wrap().items_center().gap_2()
            .child(Button::new("dictation-retranscribe").ghost().small().label(tr("dictation_again"))
                .disabled(recording || transcribing)
                .on_click(cx.listener(|this, _, _, cx| this.retry_dictation(cx))))
            .when(!recording && playable, |el| el.child(self.audio_controls("dictation", |this, cx| {
                let (audio, name) = (this.dictation.audio.clone(), this.dictation.file_name.clone());
                let saved = this.dictation_saved_file().map(Source::Upload);
                this.toggle_dictated("dictation".into(), &audio, name, saved, cx);
            }, cx))));
        // Com o cru já no campo a espera só aparece aqui quando segura o Enviar: é por onde ele se cancela.
        let status = ((transcribing && self.dictation.retrying.is_none()) || self.send_waits_here(cx)).then(|| {
            let label = tr(if self.dictation.cleaning || !transcribing { "dictation_cleaning" } else { "dictation_working" });
            div().flex().items_center().gap_2().text_sm().text_color(theme::muted())
                .child(div().id("dictation-status").role(Role::Status).aria_label(label.clone()).child(label))
                .child(div().flex_1())
                .child(Button::new("dictation-cancel").ghost().small().label(tr("dictation_cancel"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.dictation.processing() && this.dictation_here(cx) { this.dictation.again.clear(); this.discard_dictation(cx); } else { this.dictation.cancel_pending_send(); }
                        this.composer.update(cx, |input, cx| input.focus(window, cx));
                        cx.notify();
                    })))
                .into_any_element()
        });
        let countdown = self.dictation.countdown.map(|deadline| {
            let seconds = ((deadline.saturating_duration_since(Instant::now()).as_millis() + 999) / 1000).clamp(1, 3);
            let label = tr("dictation_countdown").replace("{seconds}", &seconds.to_string());
            let owner = cx.entity().downgrade();
            div().flex().items_center().gap_2()
                .child(div().id("dictation-countdown").role(Role::Status).aria_label(label.clone())
                    .text_sm().text_color(theme::accent_text()).child(label))
                .child(Button::new("dictation-countdown-cancel").ghost().small().label(tr("dictation_countdown_cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_dictation_countdown(cx))))
                .child(canvas(|_, _, _| (), move |_, _, window, _| {
                    window.on_mouse_event::<MouseDownEvent>(move |_, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = owner.update(cx, |this, cx| this.cancel_dictation_countdown(cx));
                        }
                    });
                }).w_0().h_0())
                .into_any_element()
        });
        // O erro do resultado é da sessão de destino; o do estilo e o do envio automático são desta tela.
        let message = self.dictation.error.clone().or_else(|| self.dictation.result_error.clone().filter(|_| here && self.dictation.failed_field.is_none()));
        let error = message.map(|error| div().id("dictation-error").role(Role::Alert)
            .text_sm().text_color(theme::danger()).child(error));
        let clips = self.render_clips(cx);
        let voices = self.dictation_key().or_else(|| self.composer_key()).and_then(|key| self.render_voices(&key, cx));
        let busy = voices.is_some() || clips.is_some() || controls.is_some() || status.is_some() || countdown.is_some() || error.is_some();
        let strip = (readable && busy).then(|| div().flex().flex_col().gap_2().children(voices).children(clips).children(controls).children(status).children(countdown)
            .children(error).into_any_element());
        (mic, pill.filter(|_| readable), strip)
    }

    fn dictation_failure(error: &Failure) -> String {
        // "De novo" de um áudio que a retenção já apagou: a frase da tela, não a do backend.
        if error.code.as_deref() == Some("erro_upload_inexistente") { return tr("dictation_audio_gone"); }
        match error.status {
            Some(503) => tr("dictation_unconfigured"),
            Some(401 | 403 | 429) => Self::failure(error),
            Some(_) => error.detail.clone(),
            None if error.uncertain => tr("connection_failed"),
            None => tr(&error.detail),
        }
    }
}

fn minutes_label(seconds: u64) -> String { tr_shared("status_duration_minutes", &[("n", &(seconds / 60).to_string())]) }

fn style_label(style: &str) -> String {
    tr(match style { "limpar" => "voice_style_limpar", "briefing" => "voice_style_briefing", "cru" => "dictation_style_raw", _ => "voice_style_prosa" })
}

fn dictation_insert(value: &str, range: std::ops::Range<usize>, text: &str) -> String {
    let leading = value[..range.start].chars().next_back().is_some_and(|c| !c.is_whitespace());
    let trailing = value[range.end..].chars().next().is_some_and(|c| !c.is_whitespace());
    format!("{}{text}{}", if leading { " " } else { "" }, if trailing { " " } else { "" })
}

#[cfg(test)]
mod tests {
    #[test]
    fn dictation_whole_file_goes_to_the_upload_or_the_body_never_both() {
        let (upload, body) = super::whole_file(Some("s".into()), Some(()), vec![1, 2]);
        assert_eq!((upload.map(|(name, _, bytes)| (name, bytes)), body), (Some(("s".to_owned(), vec![1, 2])), None));
        let (upload, body) = super::whole_file::<()>(None, None, vec![1, 2]);
        assert_eq!((upload.is_none(), body), (true, Some(vec![1, 2])));
    }

    #[test]
    fn dictation_upload_path_arrives_after_a_revision_but_not_after_cancel() {
        let mut state = super::Dictation::default();
        state.owner = Some((1, "id".into(), "s".into()));
        let (id, _tx) = state.begin_upload();
        // Versão ou "de novo" pedidos antes de a subida terminar trocam o `seq` do pedido.
        state.seq += 1;
        state.saved(id, Ok("/u/ditado-1.wav".into()));
        assert_eq!(state.server_path.as_deref(), Some("/u/ditado-1.wav"));
        state.cancel();
        state.owner = Some((1, "id".into(), "s".into()));
        state.saved(id, Ok("/u/velho.wav".into()));
        assert_eq!(state.server_path, None, "a subida de uma gravação cancelada não vale para a seguinte");
    }

    /// Servidor falso do `relimpar`: lê o pedido e responde `response` (vazio = conexão cortada sem resposta).
    async fn organizer(response: &'static str) -> crate::api::Api {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = crate::api::Api::new(&format!("http://{}", listener.local_addr().unwrap()), "test").unwrap();
        tokio::spawn(async move {
            loop {
                let mut stream = BufReader::new(listener.accept().await.unwrap().0);
                let (mut head, mut line) = (String::new(), String::new());
                while stream.read_line(&mut line).await.unwrap() > 2 { head.push_str(&line.to_lowercase()); line.clear(); }
                assert!(head.starts_with("post /api/ditado/relimpar "), "{head}");
                let length: usize = head.lines().find_map(|line| line.strip_prefix("content-length:")).unwrap().trim().parse().unwrap();
                stream.read_exact(&mut vec![0; length]).await.unwrap();
                stream.get_mut().write_all(response.as_bytes()).await.unwrap();
            }
        });
        api
    }

    /// Rede, HTTP e resposta sem texto: o cru já transcrito vai para o campo com a causa, e o estilo pedido fica para
    /// tentar de novo.
    #[tokio::test]
    async fn dictation_failed_organization_delivers_the_raw_text_with_the_cause() {
        let options = crate::api::DictationOptions { mode: "external_api".into(), ..Default::default() };
        let failed = super::tr("dictation_organization_failed");
        for (response, status, cause) in [
            ("", None, super::tr("connection_failed")),
            ("HTTP/1.1 503 X\r\nContent-Type: application/json\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{\"detail\":\"ocupado\"}", Some(503), "ocupado".into()),
            ("HTTP/1.1 503 X\r\nContent-Type: application/json\r\nContent-Length: 28\r\nConnection: close\r\n\r\n{\"detail\":\"server_starting\"}", Some(503), super::tr("server_starting")),
            ("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"text\":\" \"}", None, super::tr("invalid_response")),
        ] {
            let api = organizer(response).await;
            let job = super::super::dictation_pieces::Job::spawn(&tokio::runtime::Handle::current(),
                async { Ok(serde_json::json!({"text": "ela trava", "aviso": "reserva usada"})) });
            let mut raw = None;
            let (value, failure) = super::organize_pieces(&api, vec![Some(job)], Some("s"), Some("prosa"), &options, |value| { raw = Some(value); async {} }).await.unwrap();
            let raw = raw.expect("o cru sai antes da organização");
            assert_eq!((raw["text"].as_str(), raw["estilo_aplicado"].as_str(), super::organization_warning(&raw)), (Some("ela trava"), Some("cru"), None));
            assert_eq!(failure.expect("a falha vai ao log").status, status);
            assert_eq!((value["text"].as_str(), value["raw"].as_str(), value["estilo_aplicado"].as_str()), (Some("ela trava"), Some("ela trava"), Some("cru")));
            assert_eq!(super::organization_warning(&value), Some(format!("reserva usada · {failed} · {cause}")));
            let (mut state, key) = (Dictation::default(), target("x", "k:1").key);
            state.keep_clip(Some(key.clone()), "", 0..0, value, false);
            let versions = &state.clips[&key].clips[0].versions;
            assert_eq!(versions["cru"]["text"], "ela trava");
            assert!(!versions.contains_key("prosa"), "o estilo pedido volta ao relimpar quando a pessoa tocar nele");
        }
    }

    #[tokio::test]
    async fn dictation_unknown_style_goes_to_the_whole_file_without_waiting_for_the_pieces() {
        let api = crate::api::Api::new("http://127.0.0.1:1", "test").unwrap();
        let options = crate::api::DictationOptions { mode: "external_api".into(), ..Default::default() };
        let job = super::super::dictation_pieces::Job::spawn(&tokio::runtime::Handle::current(), std::future::pending());
        tokio::select! {
            biased;
            result = super::organize_pieces(&api, vec![Some(job)], None, None, &options, |_| async {}) => assert_eq!(result.unwrap_err().detail, "style_unknown"),
            _ = std::future::ready(()) => panic!("esperou os pedaços"),
        }
    }

    #[tokio::test]
    async fn dictation_whole_upload_over_the_network_waits_for_the_text() {
        let upload = |started: &std::sync::Arc<std::sync::atomic::AtomicBool>| {
            let started = started.clone();
            async move { started.store(true, std::sync::atomic::Ordering::Relaxed); Ok::<_, super::Failure>("/u/a.wav".to_owned()) }
        };
        for local in [false, true] {
            let started = std::sync::Arc::default();
            let pending = super::whole_upload(local, upload(&started));
            // Vez das outras tarefas enquanto pedaços e organização correm.
            for _ in 0..3 { tokio::task::yield_now().await; }
            assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), local, "só o disco desta máquina começa antes do texto");
            assert_eq!(pending.await.unwrap(), "/u/a.wav");
            assert!(started.load(std::sync::atomic::Ordering::Relaxed));
        }
    }

    #[tokio::test]
    async fn dictation_retry_waits_for_the_upload_in_flight_instead_of_uploading_again() {
        let sent = std::sync::atomic::AtomicBool::new(false);
        let again = || async { sent.store(true, std::sync::atomic::Ordering::Relaxed); Ok::<_, super::Failure>("de novo".to_owned()) };
        let (tx, rx) = tokio::sync::watch::channel(None);
        let (path, _) = tokio::join!(super::uploaded_or_upload(Some(rx), again()), async { tx.send_replace(Some(Ok("/u/a.wav".into()))); });
        assert_eq!(path.unwrap(), "/u/a.wav");
        assert!(!sent.load(std::sync::atomic::Ordering::Relaxed), "o áudio não sobe duas vezes");
        let (_tx, rx) = tokio::sync::watch::channel(Some(Err(super::Failure::local("connection_failed"))));
        assert_eq!(super::uploaded_or_upload(Some(rx), again()).await.unwrap(), "de novo", "subida que falhou sobe de novo, como hoje");
    }

    #[test]
    fn dictation_upload_failure_after_the_text_shows_like_today_and_keeps_the_text() {
        let mut state = super::Dictation::default();
        state.owner = Some((1, "id".into(), "s".into()));
        let (id, _tx) = state.begin_upload();
        let key = SessionKey { server: "http://m/".into(), name: "s".into(), jsonl: "/a.jsonl".into() };
        state.keep_clip(Some(key.clone()), "", 0..0, serde_json::json!({"text": "oi"}), false);
        let error = super::Failure::local("connection_failed");
        state.saved(id, Err(error.clone()));
        assert_eq!(state.result_error, Some(super::Hangar::dictation_failure(&error)));
        assert_eq!(state.clips[&key].field.text, "oi");
        // O caminho que chega depois do texto é do áudio que já está na faixa, não do próximo ditado.
        state.saved(id, Ok("/u/ditado-1.wav".into()));
        assert_eq!(state.clips[&key].clips[0].server_path.as_deref(), Some("/u/ditado-1.wav"));
        assert_eq!(state.server_path, None);
    }

    #[test]
    fn cancelling_a_version_change_gives_back_the_dictation_that_failed() {
        let mut state = Dictation::default();
        let other = Some((1, "http://m/".to_owned(), "y".to_owned()));
        *state.audio.lock().unwrap() = vec![1];
        state.owner = Some((1, "http://m/".into(), "x".into()));
        state.cleaning = true;
        state.revising = Some(super::Revising { id: 1, before: (other.clone(), Some(target("y", "k:2")), Some("falhou".into())) });
        assert!(state.cancel_revision());
        assert_eq!((state.owner.clone(), state.target.as_ref().map(|t| t.key.name.as_str())), (other, Some("y")));
        assert_eq!((state.audio.lock().unwrap().len(), state.result_error.as_deref(), state.cleaning), (1, Some("falhou"), false));
        assert!(!state.cancel_revision(), "sem troca, Cancelar é o do ditado");
    }

    #[test]
    fn limit_menu_never_offers_what_was_already_recorded() {
        let clock = |elapsed, max| super::PillClock { elapsed, max };
        assert_eq!(clock(67, 600).choices(), [300, 600, 900, 1200, 1800]);
        assert_eq!(clock(300, 600).choices(), [600, 900, 1200, 1800], "igual ao já gravado pararia na hora");
        assert_eq!(clock(1799, 1800).choices(), [1800]);
        assert!(!clock(539, 600).last_minute() && clock(540, 600).last_minute());
        assert_eq!(clock(539, 600).extended(), None, "antes do último minuto não há +5 min");
        assert_eq!(clock(552, 600).extended(), Some(900));
        assert_eq!(clock(1610, 1620).extended(), Some(1800), "até 30 min");
        assert_eq!(clock(1790, 1800).extended(), None);
        assert_eq!(clock(300, 600).share(), 0.5);
    }

    #[test]
    fn limit_that_was_not_saved_goes_back_without_cutting_the_speech() {
        let mut state = Dictation::default();
        state.organization = Some(("http://m/".into(), super::OrganizationSelection { max_seconds: 600, ..Default::default() }));
        assert_eq!(state.keep_limit("http://outra/", 900), None, "a configuração lida é de outra máquina");
        assert_eq!(state.keep_limit("http://m/", 900), Some(600));
        assert_eq!(state.organization.as_ref().unwrap().1.max_seconds, 900);
        state.recorder = Some(Recorder { stream: None, failed: Default::default(), pcm: Default::default(),
            sampled: 0, last_signal: (0., 0.), last_pcm_at: None });
        state.max_seconds = 900;
        state.restore_limit(600, 599);
        assert_eq!(state.max_seconds, 600);
        state.max_seconds = 900;
        state.restore_limit(600, 601);
        assert_eq!(state.max_seconds, 900, "já passou do de antes: voltar pararia no meio da fala");
    }

    #[test]
    fn pill_bars_grow_from_the_center_and_mirror() {
        let silent = super::pill_heights(&Default::default());
        assert!(silent.iter().all(|height| *height == super::PILL_BAR_MIN), "sem áudio, só os pontos");
        let heights = super::pill_heights(&[0., 0.5, 1.].into_iter().collect());
        let center = super::PILL_BARS / 2;
        assert_eq!(heights[center - 1], super::PILL_BAR_MAX, "a mais nova no centro");
        assert_eq!(heights[center - 1], heights[center], "espelhada");
        assert_eq!(heights[center - 2], heights[center + 1]);
        assert!(heights[center - 2] < heights[center - 1] && heights[center - 3] < heights[center - 2]);
        assert_eq!(heights[0], super::PILL_BAR_MIN, "a ponta ainda sem amostra");
    }

    /// Ditado com a voz ligada: a voz fica surda enquanto ele dita e volta como estava, inclusive se já estava silenciada.
    #[test]
    fn dictation_silences_the_live_voice_and_gives_its_mic_back() {
        let mut dictation = super::Dictation::default();
        assert!(dictation.hold_voice(false), "ditando, a voz não ouve");
        assert!(dictation.hold_voice(true), "segundo início não troca o estado guardado");
        assert_eq!(dictation.release_voice(), Some(false), "volta a ouvir");
        assert_eq!(dictation.release_voice(), None, "uma vez só");
        dictation.hold_voice(true);
        assert_eq!(dictation.release_voice(), Some(true), "silenciada antes, segue silenciada");
    }

    /// Desligar o mudo no painel durante o ditado não reabre o microfone da chamada: a escolha fica para o fim.
    #[test]
    fn panel_unmute_during_dictation_waits_for_the_end() {
        let mut dictation = super::Dictation::default();
        assert!(!dictation.voice_choice(false), "sem ditado, vale o que o painel pede");
        dictation.hold_voice(true);
        assert!(dictation.voice_choice(false), "ditando, a chamada segue surda");
        assert_eq!(dictation.release_voice(), Some(false), "no fim vale a última escolha do painel");
    }

    #[test]
    fn leaving_and_returning_cannot_restore_pending_send() {
        let mut dictation = super::Dictation::default();
        let owner = Some((1, "servidor".into(), "sessao".into()));
        dictation.observe_file_owner(owner.clone());
        dictation.prepare_send(owner.clone(), "texto".into(), vec![], false, false, true);
        dictation.observe_file_owner(Some((1, "servidor".into(), "outra".into())));
        dictation.observe_file_owner(owner.clone());
        assert!(dictation.complete_send(&owner, "texto", &[]).is_none());
    }

    #[test]
    fn group_change_cancels_send_even_when_restored_before_result() {
        let mut dictation = super::Dictation::default();
        let owner = Some((1, "servidor".into(), "sessao".into()));
        dictation.prepare_send(owner.clone(), "texto".into(), vec![], false, false, true);
        dictation.pending_send.as_mut().unwrap().recipients = Some((false, vec!["par".into()]));
        dictation.observe_send_recipients(&Some((true, vec!["par".into()])));
        dictation.observe_send_recipients(&Some((false, vec!["par".into()])));
        assert!(dictation.complete_send(&owner, "texto", &[]).is_none());
    }
    #[test]
    fn every_content_stops_recording_before_send() {
        for (draft, attachments) in [("", vec![]), ("texto", vec![]), ("", vec!["imagem".to_owned()]), ("", vec!["arquivo".to_owned()])] {
            let mut dictation = super::Dictation::default();
            let owner = Some((1, "servidor".into(), "sessao".into()));
            assert_eq!(dictation.prepare_send(owner, draft.into(), attachments, false, true, false), super::SendPreparation::Stop);
        }
    }

    #[test]
    fn send_intent_is_consumed_once_and_preserves_the_first_click() {
        let mut dictation = super::Dictation::default();
        let owner = Some((1, "servidor".into(), "sessao".into()));
        dictation.prepare_send(owner.clone(), "texto".into(), vec!["imagem".into()], false, true, false);
        assert_eq!(dictation.prepare_send(owner.clone(), "outro".into(), vec![], true, false, true), super::SendPreparation::Wait);
        let intent = dictation.complete_send(&owner, "texto", &["imagem".into()]).unwrap();
        assert!(!intent.steer);
        assert!(dictation.complete_send(&owner, "texto", &["imagem".into()]).is_none());
    }

    /// Duas conversas à vista (a principal e a da prévia): o Enter de uma não apaga nem prende o Enviar da outra.
    #[test]
    fn send_in_another_conversation_keeps_or_replaces_the_pending_one() {
        let owner = |name: &str| Some((1, "servidor".to_owned(), name.to_owned()));
        let mut dictation = super::Dictation::default();
        dictation.prepare_send(owner("a"), "de a".into(), vec![], false, false, true);
        assert_eq!(dictation.prepare_send(owner("b"), "de b".into(), vec![], false, false, false), super::SendPreparation::Ready);
        assert_eq!(dictation.pending_send.as_ref().map(|intent| intent.draft.as_str()), Some("de a"), "b não esperava nada e saiu");
        assert_eq!(dictation.prepare_send(owner("b"), "de b".into(), vec![], false, false, true), super::SendPreparation::Wait);
        assert!(dictation.complete_send(&owner("b"), "de b", &[]).is_some(), "b também espera: o pedido guardado é o dele");
    }

    #[test]
    fn typing_while_send_waits_cancels_it_at_once_and_the_next_send_takes_the_new_text() {
        let owner = Some((1, "servidor".to_owned(), "sessao".to_owned()));
        let warning = Some(super::tr("dictation_send_changed"));
        let mut dictation = super::Dictation::default();
        dictation.prepare_send(owner.clone(), "fala".into(), vec![], false, false, true);
        assert!(!dictation.drop_changed_send(&owner, "fala", true), "sem mudança, espera");
        assert!(!dictation.drop_changed_send(&Some((1, "servidor".into(), "outra".into())), "", false), "o campo de outra conversa não conta");
        assert!(dictation.drop_changed_send(&owner, "fala e avisa", true) && !dictation.send_pending());
        assert_eq!(dictation.error, warning);
        dictation.prepare_send(owner.clone(), "fala e avisa".into(), vec![], false, false, true);
        assert_eq!(dictation.error, None, "enviar de novo tira o aviso");
        assert!(dictation.complete_send(&owner, "fala e avisa", &[]).is_some());
    }

    #[test]
    fn changed_destination_or_content_cancels_pending_send() {
        for change in 0..3 {
            let mut dictation = super::Dictation::default();
            let owner = Some((1, "servidor".into(), "sessao".into()));
            dictation.prepare_send(owner.clone(), "texto".into(), vec!["imagem".into()], false, true, false);
            let current = if change == 0 { Some((1, "servidor".into(), "outra".into())) } else { owner };
            let draft = if change == 1 { "editado" } else { "texto" };
            let attachments = if change == 2 { vec![] } else { vec!["imagem".into()] };
            assert!(dictation.complete_send(&current, draft, &attachments).is_none());
            assert!(dictation.pending_send.is_none());
        }
    }
    use super::{dictation_insert, place, wav, wav_pcm, Dictation, DictationTarget, Downmix, OnLeave, Place, Recorder, Vad};
    use crate::{api::{Api, dto::SessionInfo}, delivery::SessionKey};
    use std::time::{Duration, Instant};
    #[test]
    fn dictation_timing_line_has_each_step_and_the_failure_code() {
        let ms = Duration::from_millis;
        assert_eq!(super::timing_line(ms(12), ms(300), ms(2000), ms(2312), None, None),
            "dictation.client_timing nivel=ok stop_to_file_ms=12 upload_ms=300 transcribe_ms=2000 total_ms=2312");
        assert_eq!(super::timing_line(ms(12), ms(0), ms(2000), ms(2012), None, Some("organization_failed")),
            "dictation.client_timing nivel=aviso codigo=organization_failed stop_to_file_ms=12 upload_ms=0 transcribe_ms=2000 total_ms=2012");
        let failure = crate::api::Failure { status: Some(503), detail: "texto que não entra".into(), retry_after: None, uncertain: false, code: None };
        assert_eq!(super::timing_line(ms(5), ms(0), ms(40), ms(45), Some(&failure), None),
            "dictation.client_timing nivel=erro codigo=503 stop_to_file_ms=5 upload_ms=0 transcribe_ms=40 total_ms=45");
        let coded = crate::api::Failure { code: Some("transcription_busy".into()), ..failure };
        assert!(super::timing_line(ms(5), ms(0), ms(40), ms(45), Some(&coded), None).contains(" codigo=transcription_busy "));
    }
    static CANCEL_LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    /// Cancelar aborta a tarefa: o relógio descartado grava a linha com a etapa em curso; o que terminou não grava duas.
    #[test]
    fn dictation_timing_logs_the_active_stage_when_cancelled() {
        fn keep(line: &str) { CANCEL_LINES.lock().unwrap().push(line.to_owned()); }
        let stopped = Instant::now() - Duration::from_millis(30);
        drop(super::ClientTiming::new(stopped, Duration::from_millis(5), true, keep));
        let mut transcribing = super::ClientTiming::new(stopped, Duration::from_millis(5), true, keep);
        transcribing.uploaded();
        drop(transcribing);
        super::ClientTiming::new(stopped, Duration::from_millis(5), false, keep).finish(None);
        let lines = CANCEL_LINES.lock().unwrap();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("dictation.client_timing nivel=aviso codigo=cancelled etapa=upload stop_to_file_ms=5 "), "{}", lines[0]);
        assert!(lines[1].contains(" codigo=cancelled etapa=transcribe "), "{}", lines[1]);
        assert!(lines[2].starts_with("dictation.client_timing nivel=ok stop_to_file_ms=5 upload_ms=0 "), "{}", lines[2]);
        let total: u64 = lines[0].rsplit("total_ms=").next().unwrap().parse().unwrap();
        assert!(total >= 30, "{}", lines[0]);
    }
    static PATH_LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    /// O ditado em pedaços leva a marca no fim da linha, para comparar com o arquivo inteiro no mesmo `native.log`.
    #[test]
    fn dictation_timing_marks_the_pieces_path() {
        fn keep(line: &str) { PATH_LINES.lock().unwrap().push(line.to_owned()); }
        let mut timing = super::ClientTiming::new(Instant::now(), Duration::from_millis(5), false, keep);
        timing.path = " path=pieces pieces=2 last_piece_wait_ms=900 organize_ms=400".into();
        timing.finish(None);
        let lines = PATH_LINES.lock().unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("dictation.client_timing nivel=ok stop_to_file_ms=5 upload_ms=0 "), "{}", lines[0]);
        assert!(lines[0].ends_with(" path=pieces pieces=2 last_piece_wait_ms=900 organize_ms=400"), "{}", lines[0]);
    }
    #[test]
    fn downmix_turns_48k_stereo_into_16k_mono() {
        let mut mix = Downmix::new(2, 48_000, super::PCM_LIMIT);
        let mut out = Vec::new();
        let frames: Vec<f32> = (0..480).flat_map(|_| [0.5, -0.5]).chain((0..480).flat_map(|_| [1., 1.])).collect();
        mix.push(&frames, |v: f32| v, &mut out);
        let samples: Vec<i16> = out.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert_eq!(samples.len(), 320, "10 ms a 48 kHz viram 160 amostras a 16 kHz");
        assert_eq!(samples[0], 0, "canais opostos se anulam");
        assert_eq!(samples[319], 32767);
    }
    #[test]
    fn hands_free_waits_for_speech_and_two_seconds_of_silence() {
        let base = Instant::now();
        let mut vad = Vad::default();
        for tick in 0..40 { assert!(!vad.step(0., base + Duration::from_millis(tick * 55))); }
        for tick in 40..70 { assert!(!vad.step(0.3, base + Duration::from_millis(tick * 55))); }
        for tick in 70..107 { assert!(!vad.step(0., base + Duration::from_millis(tick * 55))); }
        assert!(vad.step(0., base + Duration::from_millis(107 * 55)));
    }
    #[test]
    fn cancel_releases_audio_and_keeps_the_style_and_the_finished_clips() {
        let mut state = Dictation::default();
        assert_eq!(state.style(1), None);
        state.style = Some((1, "limpar"));
        assert_eq!(state.style(2), None);
        state.owner = Some((1, "m".into(), "s".into()));
        let key = target("s", "k:1").key;
        state.keep_clip(Some(key.clone()), "antes depois", 5..5, serde_json::json!({"text": "ação"}), false);
        assert_eq!(state.clips[&key].field.text, "antes ação depois");
        *state.audio.lock().unwrap() = vec![1, 2];
        let in_flight_audio = state.audio.clone();
        let seq = state.seq;
        state.cancel();
        in_flight_audio.lock().unwrap().push(3);
        assert!(state.audio.lock().unwrap().is_empty());
        assert!(state.owner.is_none());
        assert_eq!(state.clips[&key].clips.len(), 1, "gravar de novo ou cancelar não tira os áudios que já viraram texto");
        assert_ne!(state.seq, seq);
        assert_eq!(state.style(1), Some("limpar"));
    }
    #[test]
    fn attached_audio_keeps_original_filename_and_bytes_until_cancel() {
        let mut state = Dictation::default();
        state.owner = Some((1, "machine".into(), "session".into()));
        state.file_name = Some("ação gravada.M4A".into());
        let bytes = b"\0\0\0\x18ftypM4A ".to_vec();
        *state.audio.lock().unwrap() = bytes.clone();
        state.error = Some("failed".into());
        assert_eq!(state.file_name.as_deref(), Some("ação gravada.M4A"));
        assert_eq!(*state.audio.lock().unwrap(), bytes);
        assert!(!state.auto_send && state.clips.is_empty());
        let old_seq = state.seq;
        let old_audio = state.audio.clone();
        state.cancel();
        assert!(state.file_name.is_none() && state.owner.is_none() && state.error.is_none());
        assert!(state.audio.lock().unwrap().is_empty());
        assert_eq!(*old_audio.lock().unwrap(), bytes);
        assert_ne!(state.seq, old_seq);
    }
    #[test]
    fn audio_file_generation_changes_even_when_returning_without_active_dictation() {
        let mut state = Dictation::default();
        let original = Some((1, "machine".into(), "session-a".into()));
        let generation = state.observe_file_owner(original.clone());
        assert_eq!(state.observe_file_owner(original.clone()), generation);
        state.observe_file_owner(Some((1, "machine".into(), "session-b".into())));
        assert_ne!(state.observe_file_owner(original.clone()), generation);
        assert!(state.owner.is_none() && state.recorder.is_none() && state.request.is_none());
        let generation = state.observe_file_owner(Some((1, "machine-a".into(), String::new())));
        state.observe_file_owner(Some((1, "machine-b".into(), String::new())));
        assert_ne!(state.observe_file_owner(Some((1, "machine-a".into(), String::new()))), generation);
    }
    #[test]
    fn dictation_preserves_draft_around_cursor_or_selection_and_cancels_old_result() {
        for (value, range, expected) in [
            ("depois", 0..0, "fala depois"), ("antes", 5..5, "antes fala"),
            ("antes depois", 6..6, "antes fala depois"), ("trocar isto", 0..6, "fala isto"),
            ("ação fim", 0..6, "fala fim"), ("tudo", 0..4, "fala"),
            ("", 0..0, "fala"), ("antes\n", 6..6, "antes\nfala"),
        ] {
            let mut result = value.to_owned();
            result.replace_range(range.clone(), &dictation_insert(value, range, "fala"));
            assert_eq!(result, expected);
        }
        let mut state = Dictation::default();
        state.owner = Some((1, "m".into(), "s".into()));
        let old = state.seq;
        state.cancel();
        assert_ne!(state.seq, old);
        assert!(state.owner.is_none());
        let mut pcm = vec![0; 3203];
        pcm[3201] = 128;
        let mut recorder = Recorder { stream: None, failed: Default::default(), pcm: std::sync::Arc::new(std::sync::Mutex::new(pcm)),
            sampled: 0, last_signal: (0., 0.), last_pcm_at: None };
        assert_eq!(recorder.signal().0, 1.);
        recorder.last_pcm_at = Some(Instant::now() - Duration::from_millis(200));
        assert_eq!(recorder.signal(), (0., 0.));
    }
    #[test]
    fn wav_roundtrip_rejects_truncation_and_wrong_format() {
        let pcm = [0, 0, 0xff, 0x7f, 0, 0x80];
        let mut bytes = wav(&pcm);
        assert_eq!(wav_pcm(&bytes), Some(pcm.as_slice()));
        assert!(wav_pcm(&bytes[..bytes.len() - 1]).is_none());
        bytes[22] = 2;
        assert!(wav_pcm(&bytes).is_none());
    }

    fn target(name: &str, life: &str) -> DictationTarget {
        DictationTarget { key: SessionKey { server: "http://m/".into(), name: name.into(), jsonl: "/a.jsonl".into() },
            life: Some(life.into()), api: Api::new("http://m/", "t").unwrap() }
    }

    fn session(name: &str, life: &str, jsonl: &str) -> SessionInfo {
        SessionInfo { name: name.into(), lifecycle_id: Some(life.into()), jsonl: Some(jsonl.into()), ..Default::default() }
    }

    #[test]
    fn leaving_stops_the_recording_for_the_origin_and_never_cancels_its_request() {
        let mut state = Dictation::default();
        let origin = Some((1, "http://m/".to_owned(), "x".to_owned()));
        let other = Some((1, "http://m/".to_owned(), "y".to_owned()));
        state.owner = origin.clone();
        state.target = Some(target("x", "k:1"));
        state.recorder = Some(Recorder { stream: None, failed: Default::default(), pcm: Default::default(),
            sampled: 0, last_signal: (0., 0.), last_pcm_at: None });
        assert_eq!(state.on_leave(&origin, 1), OnLeave::Keep, "na própria sessão nada muda");
        assert_eq!(state.on_leave(&other, 1), OnLeave::Stop, "gravando: para e transcreve para a origem");
        state.recorder = None;
        assert_eq!(state.on_leave(&other, 1), OnLeave::Keep, "transcrevendo: o pedido segue");
        assert_eq!(state.on_leave(&other, 2), OnLeave::Cancel, "outra conexão descartaria a resposta");
        state.target = None;
        assert_eq!(state.on_leave(&other, 1), OnLeave::Cancel, "tela sem sessão cancela como antes");
        state.target = Some(target("x", "k:1"));
        state.result_error = Some("falhou".into());
        state.cancel();
        assert!(state.target.is_none() && state.owner.is_none() && state.result_error.is_none());
    }

    #[test]
    fn off_screen_result_goes_to_the_end_of_that_sessions_draft() {
        for (draft, expected) in [("", "fala"), ("antes", "antes fala"), ("antes\n", "antes\nfala"), ("ação", "ação fala")] {
            let mut state = Dictation::default();
            let key = target("x", "k:1").key;
            state.keep_clip(Some(key.clone()), draft, draft.len()..draft.len(), serde_json::json!({"text": "fala"}), false);
            assert_eq!(state.clips[&key].field.text, expected);
        }
        let x = target("x", "k:1");
        let list = [session("x", "k:1", "/a.jsonl"), session("y", "k:2", "/y.jsonl")];
        assert_eq!(place(&x, Some(&list[1]), Some(&list)), Place::Away(x.key.clone()));
        assert_eq!(place(&x, Some(&list[0]), Some(&list)), Place::Open);
    }

    #[test]
    fn clear_keeps_the_target_but_recreated_or_closed_is_gone() {
        let x = target("x", "k:1");
        let cleared = [session("x", "k:1", "/b.jsonl")];
        let key = SessionKey { jsonl: "/b.jsonl".into(), ..x.key.clone() };
        assert_eq!(place(&x, None, Some(&cleared)), Place::Away(key), "/clear: mesma sessão, chave do transcript novo");
        assert_eq!(place(&x, Some(&cleared[0]), Some(&cleared)), Place::Open);
        let renamed = [session("novo", "k:1", "/a.jsonl")];
        let key = SessionKey { name: "novo".into(), ..x.key.clone() };
        assert_eq!(place(&x, None, Some(&renamed)), Place::Away(key), "renomeada: mesma sessão, nome novo");
        assert_eq!(place(&x, Some(&renamed[0]), Some(&renamed)), Place::Open);
        let recreated = [session("x", "k:2", "/c.jsonl")];
        assert_eq!(place(&x, Some(&recreated[0]), Some(&recreated)), Place::Gone, "mesmo nome, outra sessão");
        assert_eq!(place(&x, None, Some(&[])), Place::Gone, "fechada");
    }

    #[test]
    fn unknown_or_failed_list_never_drops_the_text() {
        let x = target("x", "k:1");
        // Lista não lida, com erro, peer desligado ou convite encerrado: `trusted_sessions` devolve `None`.
        assert_eq!(place(&x, None, None), Place::Away(x.key.clone()), "o texto vai para o rascunho da chave guardada");
        let other = session("y", "k:2", "/y.jsonl");
        assert_eq!(place(&x, Some(&other), None), Place::Away(x.key.clone()));
        assert_eq!(place(&x, Some(&session("x", "k:1", "/a.jsonl")), None), Place::Open, "aberta é aberta mesmo sem lista");
    }

    #[test]
    fn switching_session_clears_the_screen_error_only_on_the_switch() {
        let mut state = Dictation::default();
        let origin = Some((1, "http://m/".to_owned(), "x".to_owned()));
        let other = Some((1, "http://m/".to_owned(), "y".to_owned()));
        state.owner = origin.clone();
        state.target = Some(target("x", "k:1"));
        state.observe_file_owner(origin.clone());
        state.error = Some("envio automático falhou".into());
        state.result_error = Some("rascunho mudou".into());
        state.observe_file_owner(other.clone());
        assert!(state.error.is_none(), "o erro de X não aparece em Y");
        assert!(state.result_error.is_some(), "o do resultado fica para a volta a X");
        state.error = Some("estilo".into());
        state.observe_file_owner(other.clone());
        assert_eq!(state.error.as_deref(), Some("estilo"), "erro do estilo em Y continua visível");
    }

    #[test]
    fn saved_audio_name_is_the_last_part_of_the_server_path_until_cancel() {
        let mut state = Dictation::default();
        assert_eq!(state.server_file(), None);
        state.server_path = Some("/home/u/.hangar/uploads/p-1a/s1/ditado-3.wav".into());
        assert_eq!(state.server_file(), Some("ditado-3.wav"));
        state.server_path = Some(r"C:\Users\u\.hangar\uploads\p\s\ditado.wav".into());
        assert_eq!(state.server_file(), Some("ditado.wav"));
        state.server_path = Some("ditado-4.wav".into());
        assert_eq!(state.server_file(), Some("ditado-4.wav"), "a lista de recentes guarda só o nome");
        state.cancel();
        assert_eq!(state.server_path, None);
    }

    #[test]
    fn retry_sends_the_name_or_after_clear_the_whole_path() {
        let mut state = Dictation::default();
        state.server_path = Some("/home/u/.hangar/uploads/p-1a/s1/ditado-3.wav".into());
        assert_eq!(state.saved_for_retry(true), None, "sem sessão de destino não há anexos");
        state.target = Some(target("x", "k:1"));
        assert_eq!(state.saved_for_retry(true).as_deref(), Some("ditado-3.wav"));
        assert_eq!(state.saved_for_retry(false).as_deref(), Some("/home/u/.hangar/uploads/p-1a/s1/ditado-3.wav"),
            "depois de /clear a pasta é outra: vai o caminho inteiro");
        state.server_path = None;
        assert_eq!(state.saved_for_retry(true), None, "upload que falhou: o de novo sobe a cópia em memória");
    }

    #[test]
    fn organization_unknown_mode_is_an_error_not_none() {
        let read=|mode:&str|super::OrganizationSelection::read(&serde_json::json!({"campos":{"dictation_organization_mode":{"valor":mode}}}));
        assert_eq!(read("future_mode").err().as_deref(),Some("future_mode"));
        assert_eq!(read("").unwrap().mode,"none");
        assert_eq!(read("external_api").unwrap().mode,"external_api");
    }

    #[test]
    fn dictation_max_minutes_defaults_to_five_and_caps_at_thirty() {
        let max=|value:serde_json::Value|super::OrganizationSelection::max_minutes(&value);
        assert_eq!(max(serde_json::Value::Null),5);
        assert_eq!(max(serde_json::json!(0)),5);
        assert_eq!(max(serde_json::json!("x")),5);
        assert_eq!(max(serde_json::json!(12)),12);
        assert_eq!(max(serde_json::json!("12")),12);
        assert_eq!(max(serde_json::json!(90)),30);
    }

    #[test]
    fn dictation_snapshot_keeps_an_unselected_model_and_the_original_destination() {
        let first=super::OrganizationSelection::read(&serde_json::json!({"campos":{
            "dictation_organization_mode":{"valor":"harness"},
            "dictation_claude_model":{"valor":""},
            "dictation_include_recent_messages":{"valor":true}}})).unwrap();
        let mut destination=session("destination","k:first","first.jsonl");
        destination.provider="claude".into();destination.conta=Some("first-account".into());
        let mut dictation=Dictation::default();dictation.snapshot=Some(first.options(Some(&destination)));
        let later=super::OrganizationSelection::read(&serde_json::json!({"campos":{"dictation_organization_mode":{"valor":"none"}}})).unwrap();
        destination.lifecycle_id=Some("k:second".into());destination.conta=Some("second-account".into());
        let snapshot=dictation.snapshot.as_ref().unwrap();
        assert_eq!(snapshot.model.as_deref(),Some(""),"nenhum modelo é uma escolha congelada, não herança futura");
        assert_eq!(snapshot.generation.as_deref(),Some("k:first"));assert_eq!(snapshot.account.as_deref(),Some("first-account"));
        assert!(snapshot.include_recent_messages);assert_eq!(snapshot.mode,"harness");
        assert_eq!(later.options(Some(&destination)).mode,"none");
        dictation.cancel();assert!(dictation.snapshot.is_none());
    }

    #[test]
    fn raw_version_preserves_the_spelling_references_for_the_next_revision() {
        let references=serde_json::json!([{"role":"user","text":"O projeto usa PostgreSQL"}]);
        let value=serde_json::json!({"text":"Texto organizado.","raw":"texto original","estilo_aplicado":"prosa",
            "organization_mode":"harness","recent_messages":references});
        let mut dictation=Dictation::default();let key=target("x","k:1").key;
        dictation.keep_clip(Some(key.clone()),"",0..0,value, false);
        let clip=&mut dictation.clips.get_mut(&key).unwrap().clips[0];
        let raw=clip.versions["cru"].clone();clip.result=raw.clone();
        assert_eq!(raw["text"],"texto original");
        assert_eq!(raw["recent_messages"],references,"Cru não pode obrigar a revisão seguinte a reler a conversa");
        clip.remember_versions(&raw);
        assert_eq!(clip.versions["prosa"]["text"],"Texto organizado.","voltar ao Cru não joga fora a que já veio");
        assert_eq!(clip.versions["cru"]["recent_messages"],references);
    }

    #[test]
    fn retry_of_an_audio_retention_removed_says_it_in_the_apps_words() {
        let gone = crate::api::Failure { status: Some(404), detail: "o áudio não está mais na pasta da sessão".into(),
            retry_after: None, uncertain: false, code: Some("erro_upload_inexistente".into()) };
        assert_eq!(super::Hangar::dictation_failure(&gone), crate::i18n::tr("dictation_audio_gone"));
        let other = crate::api::Failure { code: None, detail: "502: fora".into(), status: Some(502), ..gone };
        assert_eq!(super::Hangar::dictation_failure(&other), "502: fora");
    }

    #[test]
    fn saved_audio_back_to_dictation_refuses_loading_busy_or_without_session() {
        use crate::i18n::{tr, tr_shared};
        let mut state = Dictation::default();
        let ok = state.saved_audio_target(true, Some(target("x", "k:1")), "ditado-3.wav");
        assert_eq!(ok.map(|t| t.key.name).as_deref(), Ok("x"));
        assert_eq!(state.saved_audio_target(true, None, "ditado-3.wav").err(), Some(tr("attach_audio_session_changed")));
        state.recorder = Some(Recorder { stream: None, failed: Default::default(), pcm: Default::default(),
            sampled: 0, last_signal: (0., 0.), last_pcm_at: None });
        assert_eq!(state.saved_audio_target(true, Some(target("x", "k:1")), "ditado-3.wav").err(),
            Some(tr_shared("composer_aguarde_transcricao", &[])), "gravando: o ditado em curso não é trocado");
        assert_eq!(state.saved_audio_target(false, Some(target("x", "k:1")), "ditado-3.wav").err(),
            Some(tr("attach_audio_not_ready").replace("{name}", "ditado-3.wav")), "conversa carregando vem primeiro");
    }
}
