//! Liga o player do que toca no PC (`hangar-music`) no servidor: a configuração na pasta do Hangar, as
//! falhas de leitura no diário e o produtor do evento `music` na lista do dono.

use std::sync::Arc;

use hangar_music::config::ConfigFile;
use hangar_music::feed::{self, Feed};
use hangar_music::service::MusicService;
use hangar_music::{Clock, SystemClock};

use crate::routes::AppState;

/// Monta o serviço sobre `music.json` e entrega o produtor à lista do dono, que só o liga com ela aberta.
pub(crate) fn build(st: &AppState) -> Arc<MusicService> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let config = ConfigFile::new(st.hangar_dir.join("music.json"));
    let report = feed::diary(st.diag.clone());
    let service = Arc::new(MusicService::new(hangar_music::system::local(clock.clone()), clock, config, report.clone()));
    st.hub.bind_music(&Feed::new(service.clone(), report));
    service
}
