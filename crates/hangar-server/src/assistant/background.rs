//! O fundo do Assistente pedido por texto: o SVG vira imagem num processo filho deste mesmo binário, com prazo e teto de
//! memória. Um desenho pode travar ou estourar quem o pinta, e esse não pode ser o servidor.
use std::io::{Read, Write};
use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use hangar_assistant_look::{MAX_IMAGE_BYTES, MAX_SVG_BYTES, draw_svg};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// O subcomando do `hangar-server`.
pub const MODE: &str = "assistant-background";
/// Quanto o servidor espera o desenho.
pub const DEADLINE: Duration = Duration::from_secs(10);

/// Só para o filho que perdeu o servidor: com ele vivo, quem encerra é o `DEADLINE`.
const ORPHAN: Duration = Duration::from_secs(15);
/// O desenho maior usa uma fração disto; o resto é folga para as camadas dos filtros.
const MEMORY_MAX: usize = 1 << 30;
/// A saída do filho que recusou o desenho, com o motivo no stderr.
const REFUSED: u8 = 3;
const REASON_MAX: u64 = 1000;

/// O filho: o SVG no stdin, a imagem no stdout.
pub fn run() -> ExitCode {
    std::thread::spawn(|| {
        std::thread::sleep(ORPHAN);
        std::process::exit(1);
    });
    if let Err(error) = limit_memory() {
        // O prazo ainda vale, e o macOS não aceita o teto.
        eprintln!("sem teto de memória: {error}");
    }
    let mut svg = Vec::new();
    let drawn = match std::io::stdin().lock().take(MAX_SVG_BYTES as u64 + 1).read_to_end(&mut svg) {
        // O corte no teto pode partir uma letra, e quem recusa o tamanho é o `draw_svg`.
        Ok(_) => draw_svg(&String::from_utf8_lossy(&svg)).map_err(|error| error.to_string()),
        Err(error) => Err(format!("O desenho não chegou inteiro: {error}")),
    };
    match drawn {
        Ok(image) => match std::io::stdout().lock().write_all(&image) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("a imagem não foi entregue: {error}");
                ExitCode::FAILURE
            }
        },
        Err(reason) => {
            eprint!("{reason}");
            ExitCode::from(REFUSED)
        }
    }
}

/// Roda o filho `program` e devolve a imagem; `Err` com o código e a frase ao modelo. Desistir da espera encerra o filho.
pub async fn draw(program: &Path, svg: &str, deadline: Duration) -> Result<Vec<u8>, String> {
    let mut command = tokio::process::Command::new(program);
    command.arg(MODE).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let drawing = async {
        let mut child = command.spawn()?;
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        if let Some(mut stdin) = stdin {
            // O filho que cai antes de ler fecha o cano; quem conta o que houve é a saída dele.
            let _ = stdin.write_all(svg.as_bytes()).await;
        }
        let (mut image, mut reason) = (Vec::new(), Vec::new());
        if let Some(stdout) = stdout {
            stdout.take(MAX_IMAGE_BYTES as u64 + 1).read_to_end(&mut image).await?;
        }
        if let Some(stderr) = stderr {
            stderr.take(REASON_MAX).read_to_end(&mut reason).await?;
        }
        Ok::<_, std::io::Error>((child.wait().await?, image, String::from_utf8_lossy(&reason).into_owned()))
    };
    let (status, image, reason) = match tokio::time::timeout(deadline, drawing).await {
        Ok(Ok(finished)) => finished,
        Ok(Err(error)) => {
            tracing::warn!(code = "look_svg_failed", %error, "o processo que desenha o fundo do Assistente falhou");
            return Err(format!("look_svg_failed: o desenho não pôde ser feito ({})", error.kind()));
        }
        Err(_) => return Err(format!("look_svg_timeout: o desenho passou de {} s para ficar pronto; simplifique-o (menos filtros e repetições)", deadline.as_secs())),
    };
    match status.code() {
        Some(0) if !image.is_empty() && image.len() <= MAX_IMAGE_BYTES => Ok(image),
        Some(code) if code == i32::from(REFUSED) => Err(format!("look_svg_refused: {}", reason.lines().last().unwrap_or_default())),
        code => {
            tracing::warn!(code = "look_svg_failed", exit = ?code, bytes = image.len(), %reason, "o processo que desenha o fundo do Assistente falhou");
            Err("look_svg_failed: o desenho não coube na memória ou quebrou quem o pinta; simplifique-o".to_owned())
        }
    }
}

#[cfg(unix)]
fn limit_memory() -> std::io::Result<()> {
    let limit = libc::rlimit { rlim_cur: MEMORY_MAX as libc::rlim_t, rlim_max: MEMORY_MAX as libc::rlim_t };
    // SAFETY: `limit` vive durante a chamada, que só muda este processo.
    if unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

#[cfg(windows)]
fn limit_memory() -> std::io::Result<()> {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let done = |value: i32| if value == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) };
    // SAFETY: os ponteiros são da própria função. O Job fica aberto de propósito: o processo inteiro vive dentro dele.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = MEMORY_MAX;
        let size = u32::try_from(std::mem::size_of_val(&info)).unwrap_or_default();
        done(SetInformationJobObject(job, JobObjectExtendedLimitInformation, std::ptr::from_ref(&info).cast(), size))?;
        done(AssignProcessToJobObject(job, GetCurrentProcess()))
    }
}
