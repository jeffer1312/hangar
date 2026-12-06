//! Aviso que pede atenção (convite novo da empresa, pedido ou troca de acesso): pop-up, notificação do sistema com a
//! janela em segundo plano e um toque curto, o mesmo do app do celular.
use std::sync::Arc;
use std::time::Duration;

use super::*;

const SOUND: &[u8] = include_bytes!("../../../mobile/assets/sounds/invite.wav");

pub(super) fn alert(notices: Vec<Notification>, window: &mut Window, cx: &mut Context<Hangar>) {
    if notices.is_empty() { return }
    let active = window.is_window_active();
    for notice in notices { window.push_notification(if active { notice } else { notice.in_app_and_system() }, cx); }
    ring();
}

/// Só o toque, para quem já mandou a notificação do sistema por conta própria.
pub(super) fn ring() {
    std::thread::spawn(|| if let Err(error) = play() { crate::log_line(&format!("chime_failed: {error}")) });
}

fn play() -> Result<(), String> {
    let clip = Arc::new(crate::audio::decode(SOUND.to_vec(), Some("wav"))?);
    let length = clip.duration();
    let _playing = crate::audio::Playback::start(clip)?;
    std::thread::sleep(Duration::from_secs_f64(length + 0.15));
    Ok(())
}
