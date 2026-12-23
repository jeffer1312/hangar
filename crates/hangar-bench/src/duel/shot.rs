//! O print de uma página do duelo, para a miniatura e para o computador sem motor de página.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hangar_pages::chrome::{self, ChromeError};

use super::store::html_in;
use crate::service::{Service, ServiceError};

/// Largura e altura da tela em que a página abre: a do computador e a do celular.
const SCREENS: [(u32, u32); 2] = [(1280, 800), (390, 844)];
/// O recorte sai em escala 2: mais alto que isto, o print pesa demais para o navegador e para o app.
const HEIGHT_MAX: u32 = 5000;
/// As animações de entrada terminam antes do print.
const SETTLE_MS: u32 = 700;
/// Quanto um pedido espera os da frente.
const TURN: Duration = Duration::from_secs(30);

fn clip((width, height): (u32, u32)) -> String {
    format!(
        "(async()=>{{await new Promise(r=>setTimeout(r,{SETTLE_MS}));window.scrollTo(0,0);const h=document.documentElement.scrollHeight;\
return {{clip:{{x:0,y:0,width:{width},height:Math.min(Math.max(h,{height}),{HEIGHT_MAX})}}}}}})()"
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

async fn on_disk<T: Send + 'static>(job: impl FnOnce() -> Result<T, ServiceError> + Send + 'static) -> Result<T, ServiceError> {
    tokio::task::spawn_blocking(job).await.unwrap_or_else(|join| Err(ServiceError::Io(join.to_string())))
}

/// O PNG, do disco ou desenhado agora. Um desenho por vez neste servidor: os aparelhos que pedem a mesma miniatura dividem
/// o primeiro. `chromium` só é procurado quando falta o print.
pub(crate) async fn png(service: &Arc<Service>, run_id: &str, page_id: &str, width: Option<&str>, chromium: fn() -> Option<PathBuf>) -> Result<Vec<u8>, ServiceError> {
    let screen = SCREENS.into_iter().find(|screen| width == Some(screen.0.to_string().as_str())).ok_or_else(|| ServiceError::Invalid("width: use 1280 ou 390".to_owned()))?;
    let (me, run, page) = (service.clone(), run_id.to_owned(), page_id.to_owned());
    let dir = on_disk(move || me.duel_page_dir(&run, &page)).await?;
    let cache = dir.join(format!("shot-{}.png", screen.0));
    if let Some(png) = drawn(&cache).await {
        return Ok(png);
    }
    let _turn = tokio::time::timeout(TURN, service.shots.lock()).await.map_err(|_| ServiceError::ImageFailed("a fila de imagens está cheia".to_owned()))?;
    if let Some(png) = drawn(&cache).await {
        return Ok(png);
    }
    let (bin, html) = on_disk(move || Ok((chromium().ok_or(ServiceError::NoImage)?, html_in(&dir)?))).await?;
    let shot = chrome::render_screen(Some(bin), &html, screen, &clip(screen)).await.map_err(|error| match error {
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
        for width in [None, Some("1000"), Some("0390"), Some("")] {
            assert!(matches!(png(&service, "r1", &page, width, absent).await, Err(ServiceError::Invalid(_))), "{width:?}");
        }
        assert!(matches!(png(&service, "r1", "pg-nada", Some("390"), absent).await, Err(ServiceError::Missing(_))));
        assert_eq!(png(&service, "r1", &page, Some("390"), absent).await, Err(ServiceError::NoImage));
        let broken: fn() -> Option<PathBuf> = || Some(PathBuf::from("/nao/existe/chromium"));
        assert!(matches!(png(&service, "r1", &page, Some("390"), broken).await, Err(ServiceError::ImageFailed(_))), "falha pede outra tentativa, não diz que falta navegador");

        let dir = service.duel_page_dir("r1", &page).unwrap();
        assert!(!dir.join("shot-390.png").exists(), "a falha não fica guardada");
        std::fs::write(dir.join("shot-390.png"), b"imagem").unwrap();
        let unused: fn() -> Option<PathBuf> = || panic!("o print guardado não procura o navegador");
        assert_eq!(png(&service, "r1", &page, Some("390"), unused).await, Ok(b"imagem".to_vec()));
        assert_eq!(png(&service, "r1", &page, Some("1280"), absent).await, Err(ServiceError::NoImage), "cada largura tem o seu");
    }
}
