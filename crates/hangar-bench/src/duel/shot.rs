//! O print de uma página do duelo, para a miniatura e para o computador sem motor de página.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hangar_pages::chrome::{self, ChromeError};

use super::store::html_in;
use crate::http::on_disk;
use crate::service::{Service, ServiceError};

/// Um print que a rota sabe fazer.
struct Frame {
    /// O nome dele na pasta da execução.
    file: &'static str,
    /// Largura e altura da tela em que a página abre.
    screen: (u32, u32),
    /// Até onde o recorte desce.
    height_max: u32,
    scale: u32,
}

/// Mais alto que isto em escala 2, o print pesa demais para o navegador e para o app.
const HEIGHT_MAX: u32 = 5000;
const DESKTOP: Frame = Frame { file: "shot-1280.png", screen: (1280, 800), height_max: HEIGHT_MAX, scale: 2 };
/// Só a primeira tela: é o que a miniatura mostra, e a página inteira pesaria à toa.
const DESKTOP_TOP: Frame = Frame { file: "shot-1280-top.png", screen: (1280, 800), height_max: 800, scale: 1 };
const PHONE: Frame = Frame { file: "shot-390.png", screen: (390, 844), height_max: HEIGHT_MAX, scale: 2 };
/// As animações de entrada terminam antes do print.
const SETTLE_MS: u32 = 700;
/// Quanto um pedido espera os da frente.
const TURN: Duration = Duration::from_secs(30);

fn frame(width: Option<&str>, top: Option<&str>) -> Result<Frame, ServiceError> {
    match (width, top) {
        (Some("1280"), None) => Ok(DESKTOP),
        (Some("1280"), Some("1")) => Ok(DESKTOP_TOP),
        (Some("390"), None) => Ok(PHONE),
        _ => Err(ServiceError::Invalid("use width=1280, width=1280&top=1 ou width=390".to_owned())),
    }
}

fn clip(&Frame { screen: (width, height), height_max, .. }: &Frame) -> String {
    format!(
        "(async()=>{{await new Promise(r=>setTimeout(r,{SETTLE_MS}));window.scrollTo(0,0);const h=document.documentElement.scrollHeight;\
return {{clip:{{x:0,y:0,width:{width},height:Math.min(Math.max(h,{height}),{height_max})}}}}}})()"
    )
}

/// O que já foi desenhado; o que não se lê é desenhado de novo.
async fn drawn(cache: &Path) -> Option<Vec<u8>> {
    match tokio::fs::read(cache).await {
        Ok(png) => Some(png),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            eprintln!("hangar-server bench: {}: {error}; o print sai de novo", cache.display());
            None
        }
    }
}

/// O PNG, do disco ou desenhado agora. Um desenho por vez neste servidor: os aparelhos que pedem a mesma miniatura dividem
/// o primeiro. `chromium` só é procurado quando falta o print.
pub(crate) async fn png(service: &Arc<Service>, run_id: &str, page_id: &str, width: Option<&str>, top: Option<&str>, chromium: fn() -> Option<PathBuf>) -> Result<Vec<u8>, ServiceError> {
    let frame = frame(width, top)?;
    let (me, run, page) = (service.clone(), run_id.to_owned(), page_id.to_owned());
    let dir = on_disk(move || me.duel_page_dir(&run, &page)).await?;
    let cache = dir.join(frame.file);
    if let Some(png) = drawn(&cache).await {
        return Ok(png);
    }
    let _turn = tokio::time::timeout(TURN, service.shots.lock()).await.map_err(|_| ServiceError::ImageFailed("a fila de imagens está cheia".to_owned()))?;
    if let Some(png) = drawn(&cache).await {
        return Ok(png);
    }
    let (bin, html) = on_disk(move || Ok((chromium().ok_or(ServiceError::NoImage)?, html_in(&dir)?))).await?;
    let shot = chrome::render_screen(Some(bin), &html, frame.screen, frame.scale, &clip(&frame)).await.map_err(|error| match error {
        ChromeError::Absent => ServiceError::NoImage,
        ChromeError::Failed(reason) => ServiceError::ImageFailed(reason.to_owned()),
    })?;
    let png = shot.drawn.map_err(ServiceError::ImageFailed)?.png;
    // Sem gravar, quem pediu recebe o print, e o próximo pedido desenha de novo.
    on_disk(move || {
        if let Err(error) = hangar_core::fs::atomic_write(&cache, &png) {
            eprintln!("hangar-server bench: {}: {error}", cache.display());
        }
        Ok(png)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duel::store::fixture::{Disk, secret_agents};

    #[tokio::test]
    async fn a_shot_comes_from_the_disk_or_says_why_there_is_none() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales"], &secret_agents(), &[]);
        let service = disk.service();
        let page = service.duel("r1").unwrap()["asks"][0]["pages"][0].as_str().unwrap().to_owned();
        let absent: fn() -> Option<PathBuf> = || None;
        for (width, top) in [(None, None), (Some("1000"), None), (Some("0390"), None), (Some(""), None), (Some("390"), Some("1")), (Some("1280"), Some("2")), (None, Some("1"))] {
            assert!(matches!(png(&service, "r1", &page, width, top, absent).await, Err(ServiceError::Invalid(_))), "{width:?} {top:?}");
        }
        assert!(matches!(png(&service, "r1", "pg-nada", Some("390"), None, absent).await, Err(ServiceError::Missing(_))));
        assert_eq!(png(&service, "r1", &page, Some("390"), None, absent).await, Err(ServiceError::NoImage));
        let broken: fn() -> Option<PathBuf> = || Some(PathBuf::from("/nao/existe/chromium"));
        assert!(matches!(png(&service, "r1", &page, Some("390"), None, broken).await, Err(ServiceError::ImageFailed(_))), "falha pede outra tentativa, não diz que falta navegador");

        let dir = service.duel_page_dir("r1", &page).unwrap();
        assert!(!dir.join("shot-390.png").exists(), "a falha não fica guardada");
        std::fs::write(dir.join("shot-390.png"), b"imagem").unwrap();
        let unused: fn() -> Option<PathBuf> = || panic!("o print guardado não procura o navegador");
        assert_eq!(png(&service, "r1", &page, Some("390"), None, unused).await, Ok(b"imagem".to_vec()));
        std::fs::write(dir.join("shot-1280-top.png"), b"topo").unwrap();
        assert_eq!(png(&service, "r1", &page, Some("1280"), Some("1"), unused).await, Ok(b"topo".to_vec()));
        assert_eq!(png(&service, "r1", &page, Some("1280"), None, absent).await, Err(ServiceError::NoImage), "cada print tem o seu arquivo");
    }
}
