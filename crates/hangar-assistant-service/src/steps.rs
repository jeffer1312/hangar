//! As linhas de "O que ele conferiu" da rodada e o logo de cada integração.
use std::collections::HashMap;

use hangar_api::assistant::{IntegrationLogo, Round};
use hangar_integrations::{IntegrationConfig, Transport, brand_for};

use super::Host;

/// O logo de uma integração configurada: o da marca do preset dela ou do endereço (`brand_for`).
pub fn logo_of(config: &IntegrationConfig) -> Option<IntegrationLogo> {
    let url = match &config.transport {
        Transport::RemoteHttp { url, .. } => Some(url.as_str()),
        Transport::LocalStdio { .. } | Transport::Builtin { .. } => None,
    };
    brand_for(config.preset.as_deref(), url).and_then(|brand| IntegrationLogo::from_icon(&brand.icon))
}

/// A rodada com as linhas de "O que ele conferiu" (`Round::steps`), montadas agora: no fuso da máquina e com cada
/// integração configurada e o logo do preset dela, para a de id que não diz o serviço (`trabalho` com preset do Slack)
/// e a que parece outro (`slack-export` de outro preset).
pub fn with_steps(st: &dyn Host, mut round: Round) -> Round {
    let logos: HashMap<String, Option<IntegrationLogo>> = match st.integrations() {
        Ok(configs) => configs.iter().map(|config| (config.id.clone(), logo_of(config))).collect(),
        Err(error) => {
            tracing::warn!(code = "assistant_integrations_unreadable", "registro de integrações ilegível: {}", error);
            HashMap::new()
        }
    };
    round.steps = hangar_assistant::round_steps(&round.calls, &round.actions, super::round::local_zone(), &logos);
    round
}
