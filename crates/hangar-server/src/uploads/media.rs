//! Derivados best-effort, publicados pelo mesmo cofre; transcrição usa o provedor existente.
use super::store::{MAX_UPLOAD_BYTES, UploadStore, extension};
use bytes::Bytes;
use futures_util::stream;
use std::{
    collections::HashMap,
    future::Future,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::AsyncReadExt, sync::watch};

/// Quadros e fala de um vídeo, entregues depois do upload (`media=later`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub frames: Vec<PathBuf>,
    pub transcript: String,
}

/// Teto de um pedido de `upload-media`: abaixo do tempo que o envio nativo espera sem resposta.
pub const WAIT_CAP: Duration = Duration::from_secs(45);
/// Quanto tempo o resultado fica guardado depois de pronto.
const KEEP: Duration = Duration::from_secs(600);

/// Mídia em processamento ou pronta, só pelo id: a sessão muda no meio (`/clear`, troca de nome,
/// conversa nova), o id não, e ele é aleatório o bastante para valer como chave de acesso. Só em
/// memória: reiniciar o servidor perde o registro, e o cliente segue só com o vídeo, como quando a
/// transcrição falha.
#[derive(Clone)]
pub struct MediaJobs {
    jobs: Arc<Mutex<HashMap<String, watch::Receiver<Option<Media>>>>>,
    // Uma por vez: cada uma roda ffmpeg e ocupa uma vaga de transcrição até o fim.
    queue: Arc<tokio::sync::Semaphore>,
}

pub enum Waited {
    Unknown,
    Pending,
    Done(Media),
}

impl Default for MediaJobs {
    fn default() -> Self {
        Self { jobs: Arc::default(), queue: Arc::new(tokio::sync::Semaphore::new(1)) }
    }
}

impl MediaJobs {
    pub fn start(&self, id: String, work: impl Future<Output = Media> + Send + 'static) {
        let (tx, rx) = watch::channel(None);
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), rx);
        let (jobs, queue) = (self.jobs.clone(), self.queue.clone());
        tokio::spawn(async move {
            let turn = queue.acquire_owned().await;
            // Tarefa própria: se o trabalho cair, o registro ainda sai no fim do prazo.
            if let Ok(media) = tokio::spawn(work).await {
                tx.send_replace(Some(media));
            }
            drop((turn, tx));
            tokio::time::sleep(KEEP).await;
            jobs.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        });
    }

    pub async fn wait(&self, id: &str, cap: Duration) -> Waited {
        let Some(mut rx) = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned() else {
            return Waited::Unknown;
        };
        match tokio::time::timeout(cap, rx.wait_for(Option::is_some)).await {
            Ok(Ok(media)) => media.clone().map_or(Waited::Pending, Waited::Done),
            // A tarefa caiu sem entregar: sem isto o cliente esperaria para sempre.
            Ok(Err(_)) => Waited::Unknown,
            Err(_) => Waited::Pending,
        }
    }
}

fn command(program: &str, args: &[String]) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for key in crate::terminal_process::PRIVATE_ENV_KEYS {
        command.env_remove(key);
    }
    command
}

async fn run(program: &str, args: &[String], timeout: u64) -> Option<Vec<u8>> {
    let mut command = command(program, args);
    let mut tree = crate::terminal_process::CommandTree::configure(&mut command).ok()?;
    let mut child = command.spawn().ok()?;
    if tree.attach(&child).is_err() {
        let _ = child.kill().await;
        return None;
    }
    let mut stdout = child.stdout.take()?;
    let read = tokio::spawn(async move {
        let mut output = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let n = stdout.read(&mut buffer).await?;
            if n == 0 {
                return Ok::<_, io::Error>(output);
            }
            if output.len() < 4096 {
                output.extend_from_slice(&buffer[..n.min(4096 - output.len())]);
            }
        }
    });
    let waited = tokio::time::timeout(
        Duration::from_secs(timeout),
        crate::terminal_process::leader_exited(&mut child),
    )
    .await;
    crate::terminal_process::finish(&mut tree).await;
    let status = child.wait().await.ok();
    let output = read.await.ok().and_then(Result::ok);
    if matches!(waited, Ok(Ok(()))) && status.is_some_and(|s| s.success()) {
        output
    } else {
        None
    }
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| s.to_string()).collect()
}
async fn file_stream(source: &Path) -> io::Result<impl futures_util::Stream<Item = io::Result<Bytes>> + use<>> {
    let file = tokio::fs::File::open(source).await?;
    Ok(stream::try_unfold(file, |mut file| async move {
        let mut chunk = vec![0; 64 * 1024];
        let n = file.read(&mut chunk).await?;
        chunk.truncate(n);
        Ok::<_, io::Error>((n > 0).then(|| (Bytes::from(chunk), file)))
    }))
}

async fn publish(
    store: &UploadStore,
    project: &str,
    session: &str,
    source: &Path,
    name: &str,
) -> Option<PathBuf> {
    store
        .publish_derivative(project, session, name, file_stream(source).await.ok()?)
        .await
        .ok()
}

async fn duration_of(src: &str) -> f64 {
    probe_seconds(&["-show_entries", "format=duration"], src).await
}

/// Onde a imagem termina: a duração do arquivo é a da faixa mais longa, e esconderia um vídeo cortado com o som
/// inteiro. O começo soma porque a imagem pode entrar depois do som.
async fn picture_end_of(src: &str) -> f64 {
    probe_seconds(&["-select_streams", "v:0", "-show_entries", "stream=start_time,duration"], src).await
}

async fn probe(entries: &[&str], format: &str, src: &str) -> Option<String> {
    let mut values = vec!["-v", "error"];
    values.extend_from_slice(entries);
    values.extend_from_slice(&["-of", format, src]);
    run("ffprobe", &args(&values), 30).await.and_then(|v| String::from_utf8(v).ok())
}

/// A soma dos valores pedidos; valor ilegível dá 0.
async fn probe_seconds(entries: &[&str], src: &str) -> f64 {
    probe(entries, "default=noprint_wrappers=1:nokey=1", src)
        .await
        .and_then(|v| v.split_whitespace().map(str::parse::<f64>).sum::<Result<f64, _>>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0)
}

pub async fn extract(
    store: &UploadStore,
    project: &str,
    session: &str,
    path: &Path,
) -> (Vec<PathBuf>, Option<Vec<u8>>) {
    if !is_video(path) {
        return (vec![], None);
    }
    let scratch = std::env::temp_dir().join(format!(
        "hangar-media-{}",
        match crate::accounts::claude_login::nonce() {
            Ok(v) => v,
            Err(_) => return (vec![], None),
        }
    ));
    let Ok(_owned) = crate::accounts::storage::NewDirectory::create(&scratch) else {
        return (vec![], None);
    };
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return (vec![], None);
    };
    // Lido direto do cofre: a pasta temporária pode ficar na RAM, e o vídeo tem até 4 GiB.
    let Ok(src) = store.resolve(project, session, name) else {
        return (vec![], None);
    };
    let src = src.to_string_lossy().into_owned();
    let marks = frame_positions(duration_of(&src).await);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut frames = vec![];
    for (i, time) in marks.into_iter().enumerate() {
        let dest = scratch.join(format!("frame-{i}.jpg"));
        let dest_text = dest.to_string_lossy();
        if run(
            "ffmpeg",
            &args(&[
                "-nostdin",
                "-y",
                "-ss",
                &format!("{time:.2}"),
                "-i",
                &src,
                "-frames:v",
                "1",
                "-vf",
                "scale='min(1568,iw)':-2",
                "-q:v",
                "4",
                &dest_text,
            ]),
            25,
        )
        .await
        .is_some()
            && let Some(path) = publish(
                store,
                project,
                session,
                &dest,
                &format!("{stem}-q{}.jpg", i + 1),
            )
            .await
        {
            frames.push(path);
        }
    }
    let audio = scratch.join("audio.m4a");
    let audio_text = audio.to_string_lossy();
    let audio = if run(
        "ffmpeg",
        &args(&[
            "-nostdin",
            "-y",
            "-i",
            &src,
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            &audio_text,
        ]),
        90,
    )
    .await
    .is_some()
    {
        if publish(
            store,
            project,
            session,
            &audio,
            &format!("{stem}-audio.m4a"),
        )
        .await
        .is_some()
        {
            tokio::fs::read(&audio).await.ok()
        } else {
            None
        }
    } else {
        None
    };
    (frames, audio)
}

pub fn is_video(path: &Path) -> bool {
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    ["mp4", "mov", "webm", "mkv", "m4v", "avi"].contains(&ext.as_str())
}

pub fn frame_positions(duration: f64) -> Vec<f64> {
    if duration > 0.0 && duration.is_finite() {
        (0..6).map(|i| duration * (i as f64 + 0.5) / 6.0).collect()
    } else {
        vec![0.0]
    }
}
/// Quadros e fala do vídeo; outro arquivo devolve vazio.
pub async fn process(st: &crate::routes::AppState, store: &UploadStore, project: &str, session: &str, path: &Path) -> Media {
    let (frames, audio) = extract(store, project, session, path).await;
    let transcript = match audio {
        Some(audio) => transcribe(st, audio).await,
        None => String::new(),
    };
    Media { frames, transcript }
}

/// Como o [`process`], e deixa a compactação do vídeo grande rodando depois: a mensagem não espera por ela.
pub async fn process_then_compact(st: &Arc<crate::routes::AppState>, store: &UploadStore, project: &str, session: &str, path: &Path) -> Media {
    let media = process(st, store, project, session, path).await;
    if !compactable(path).await { return media; }
    let (st, store, project, session, path) = (st.clone(), store.clone(), project.to_owned(), session.to_owned(), path.to_owned());
    tokio::spawn(async move {
        if let Err(cause) = compact(&st.hangar_dir.join("uploads-compact"), &store, &project, &session, &path).await {
            st.diag.report("rust.uploads_failed", "", cause, "o vídeo grande não pôde ser compactado; ficou o original");
        }
    });
    media
}

/// O H.264 só cabe nestes recipientes sem trocar a extensão, que faz parte do caminho já citado na conversa.
async fn compactable(path: &Path) -> bool {
    let ext = extension(&path.to_string_lossy());
    ["mp4", "mov", "m4v"].contains(&ext.as_str())
        && tokio::fs::metadata(path).await.is_ok_and(|meta| meta.len() > MAX_UPLOAD_BYTES)
}

/// Uma por vez: também garante que a pasta de trabalho tem um dono só.
static COMPACTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const COMPACT_TIMEOUT_S: u64 = 2 * 60 * 60;
/// O que sobra livre para as sessões depois de um vídeo grande.
pub(super) const DISK_MARGIN_MIB: u64 = 1024;

/// As faixas de som a levar, das linhas `índice,codec,etiqueta` do `ffprobe`. A do Áudio Espacial do iPhone (`apac`) fica:
/// o `ffmpeg` não a lê, e o som dela é o da faixa comum ao lado. Outra faixa ilegível é som que se perderia: `None`.
fn audio_to_keep(listing: &str) -> Option<Vec<String>> {
    let (mut maps, mut spatial) = (Vec::new(), false);
    for line in listing.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split(',').collect();
        match fields[..] {
            [_, _, "apac", ..] => spatial = true,
            [_, "" | "unknown" | "none", ..] | [_] | [] => return None,
            [index, ..] => maps.extend(["-map".to_owned(), format!("0:{index}")]),
        }
    }
    (!spatial || !maps.is_empty()).then_some(maps)
}

/// `size`: passar do original já perdeu, e o `ffmpeg` para ali.
fn compact_args(src: &str, dest: &str, audio: Vec<String>, size: u64) -> Vec<String> {
    // Duas threads: roda em segundo plano, numa máquina que está trabalhando.
    let mut all = args(&["-nostdin", "-y", "-xerror", "-threads", "2", "-i", src, "-map", "0:v:0"]);
    all.extend(audio);
    all.extend(args(&[
        "-vf", "scale=w='min(1920,iw)':h='min(1920,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2",
        "-fpsmax", "30", "-c:v", "libx264", "-preset", "veryfast", "-crf", "28", "-pix_fmt", "yuv420p", "-threads", "2",
        "-c:a", "aac", "-b:a", "96k", "-movflags", "+faststart", "-fs", &size.to_string(), dest,
    ]));
    all
}

/// Vídeo acima do teto comum vira 1080p a 30 quadros, no mesmo caminho. Na dúvida (duração diferente, ganho
/// pequeno), fica o original. `Err` traz a causa para o diário.
async fn compact(scratch: &Path, store: &UploadStore, project: &str, session: &str, path: &Path) -> Result<(), &'static str> {
    let name = path.file_name().and_then(|s| s.to_str()).ok_or("upload_compact_unreadable")?;
    let _turn = COMPACTING.lock().await;
    let source = tokio::fs::metadata(path).await.map_err(|_| "upload_compact_unreadable")?;
    let size = source.len();
    // Sobra de um servidor encerrado no meio.
    match crate::accounts::storage::remove_tree(scratch) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err("upload_compact_scratch"),
        _ => {}
    }
    let _owned = crate::accounts::storage::NewDirectory::create(scratch).map_err(|_| "upload_compact_scratch")?;
    let src = store.resolve(project, session, name).map_err(|_| "upload_compact_unreadable")?;
    let src = src.to_string_lossy().into_owned();
    // O resultado existe duas vezes por um instante: na pasta de trabalho e no cofre.
    if hangar_terminal_launch::free_mib(scratch).is_some_and(|free| free < (size >> 20) * 2 + DISK_MARGIN_MIB) { return Err("upload_compact_no_space") }
    let before = picture_end_of(&src).await;
    if before == 0.0 { return Err("upload_compact_no_duration") }
    let dest = scratch.join(format!("compact.{}", extension(name)));
    let dest_text = dest.to_string_lossy().into_owned();
    let listing = probe(&["-select_streams", "a", "-show_entries", "stream=index,codec_name,codec_tag_string"], "csv=p=0", &src).await
        .ok_or("upload_compact_unreadable")?;
    let audio = audio_to_keep(&listing).ok_or("upload_compact_audio_unreadable")?;
    run("ffmpeg", &compact_args(&src, &dest_text, audio, size), COMPACT_TIMEOUT_S).await.ok_or("upload_compact_failed")?;
    let compacted = tokio::fs::metadata(&dest).await.map_err(|_| "upload_compact_failed")?.len();
    // O corte do `-fs` para um pouco antes do tamanho pedido.
    if compacted >= size / 10 * 9 { return Ok(()) }
    let after = picture_end_of(&dest_text).await;
    if after == 0.0 || (before - after).abs() > 2.0 { return Err("upload_compact_truncated") }
    let stream = file_stream(&dest).await.map_err(|_| "upload_compact_failed")?;
    store.replace(project, session, name, &source, stream).await.map_err(|_| "upload_compact_replace")
}

/// O áudio do vídeo, no perfil de vídeo; falha vira texto vazio e o anexo segue.
pub async fn transcribe(st: &crate::routes::AppState, audio: Vec<u8>) -> String {
    crate::transcription::routes::transcribe_here(st, audio.into(), Some("audio.m4a".into()), crate::transcription::model::Profile::Video)
        .await
        .map(|t| t.text.trim().to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(text: &str) -> Media {
        Media { frames: vec![PathBuf::from("/up/q1.jpg")], transcript: text.into() }
    }

    #[tokio::test]
    async fn wait_returns_pending_at_the_cap_and_the_result_once_ready() {
        let jobs = MediaJobs::default();
        let (finish, finished) = tokio::sync::oneshot::channel::<()>();
        jobs.start("id1".into(), async move {
            finished.await.ok();
            done("ola")
        });
        assert!(matches!(jobs.wait("id1", Duration::from_millis(20)).await, Waited::Pending));
        finish.send(()).unwrap();
        match jobs.wait("id1", Duration::from_secs(5)).await {
            Waited::Done(media) => assert_eq!(media, done("ola")),
            _ => panic!("esperava a mídia pronta"),
        }
    }

    #[tokio::test]
    async fn unknown_id_or_a_job_that_died_is_unknown() {
        let jobs = MediaJobs::default();
        assert!(matches!(jobs.wait("nada", Duration::from_millis(20)).await, Waited::Unknown));
        jobs.start("caiu".into(), async { panic!("ffmpeg caiu") });
        assert!(matches!(jobs.wait("caiu", Duration::from_secs(5)).await, Waited::Unknown));
    }

    #[tokio::test]
    async fn jobs_run_one_at_a_time() {
        let jobs = MediaJobs::default();
        let (finish, finished) = tokio::sync::oneshot::channel::<()>();
        jobs.start("primeiro".into(), async move {
            finished.await.ok();
            done("1")
        });
        jobs.start("segundo".into(), async { done("2") });
        assert!(matches!(jobs.wait("segundo", Duration::from_millis(50)).await, Waited::Pending));
        finish.send(()).unwrap();
        assert!(matches!(jobs.wait("segundo", Duration::from_secs(5)).await, Waited::Done(_)));
    }

    #[test]
    fn media_tools_do_not_inherit_server_authority() {
        let command = command("ffprobe", &args(&["-v", "error"]));
        let removed: Vec<_> = command
            .as_std()
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect();
        for key in [
            "HANGAR_INTERNAL_SECRET",
            "CP_AUTH_TOKEN",
            "HANGAR_RUNTIME_INSTANCE", "HANGAR_AUTH_CONTEXT",
            "HANGAR_PLUGIN_TOKEN",
        ] {
            assert!(removed.iter().any(|name| name == key), "{key} chega ao ffmpeg");
        }
    }
    #[test]
    fn compaction_drops_only_the_spatial_twin_of_a_readable_track() {
        let maps = |listing| audio_to_keep(listing).map(|maps| maps.join(" "));
        assert_eq!(maps("1,aac,mp4a\n2,unknown,apac\n3,pcm_s16le,sowt\n").as_deref(), Some("-map 0:1 -map 0:3"));
        assert_eq!(maps("").as_deref(), Some(""), "vídeo sem som");
        assert_eq!(maps("1,aac,mp4a\n2,unknown,zzzz\n"), None);
        assert_eq!(maps("1,unknown,apac\n"), None);
    }
    #[test]
    fn frames_cover_entire_video_and_unknown_duration_uses_start() {
        assert_eq!(
            frame_positions(120.0),
            vec![10.0, 30.0, 50.0, 70.0, 90.0, 110.0]
        );
        assert_eq!(frame_positions(0.0), vec![0.0]);
        assert_eq!(frame_positions(f64::NAN), vec![0.0]);
    }
}
