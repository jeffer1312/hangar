//! Binários preparados antes de reiniciar o serviço.
use super::{
    Service,
    releases::{self, Release, Source},
};
impl Service {
    pub fn prepare(
        &self,
        release: Option<&Release>,
        source: &(dyn Source + Sync),
        platform: Option<&str>,
    ) -> Result<(), String> {
        let tag = releases::tag_for(
            &self
                .git(&["rev-parse", "--abbrev-ref", "HEAD"], 30)
                .map(|v| v.stdout.trim().to_owned())
                .unwrap_or_default(),
        );
        let mut held = vec![];
        let warnings = releases::fetch(source, releases::BASE, Some(&tag), platform,
            &self.home.join(".hangar/bin"), release, Some(&mut held)).unwrap_or_default();
        for warning in warnings.into_iter().chain(releases::publish(&held)) {
            self.state().warn(&warning);
        }
        self.refresh_chromium();
        Ok(())
    }
}
