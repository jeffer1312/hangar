//! Catálogo declarativo de integrações MCP prontas para conexão rápida.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::model::BuiltinService;

const RAW_CATALOG: &str = include_str!("catalog.json");

static CATALOG: OnceLock<Vec<CatalogPreset>> = OnceLock::new();

/// Modelo de autenticação esperado por um preset do catálogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PresetAuthKind {
    /// Servidor público: conecta sem token.
    #[serde(rename = "none")]
    None,
    /// Token pessoal enviado como `Authorization: Bearer` (servidor sem registro dinâmico de cliente).
    #[serde(rename = "bearer")]
    Bearer,
    #[serde(rename = "oauth_dcr")]
    OAuthDcr,
    #[serde(rename = "oauth_manual_client")]
    OAuthManualClient,
    /// App público do Hangar no provedor (ver [`HangarAppOAuth`]).
    #[serde(rename = "oauth_hangar_app")]
    OAuthHangarApp,
}

/// OAuth do app público do Hangar: PKCE S256 sem segredo, com retorno pelo esquema `hangar://` dos apps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HangarAppOAuth {
    /// Serviço nativo que a integração criada por este preset usa.
    pub service: BuiltinService,
    pub client_id: String,
    pub authorize_url: String,
    pub token_url: String,
    pub redirect_uri: String,
    /// Parâmetro da URL de autorização que leva os escopos (o Slack pede `user_scope` para token de usuário).
    pub scope_param: String,
    pub scopes: Vec<String>,
}

/// Guia curto de configuração em português para provedores com `Client ID` manual.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupGuide {
    pub title: String,
    pub steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs_hint: Option<String>,
    /// Página do provedor onde a configuração começa (botão "Abrir" nos clientes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    /// Endereço de retorno desta máquina, preenchido por [`catalog_for_port`] para quem exige redirecionamento local.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
}

/// Marca do serviço: logo (`icon`, nome do arquivo que os clientes embutem) e a cor de fundo dele, `#RRGGBB`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brand {
    pub icon: String,
    pub color: String,
}

/// Definição declarativa de um servidor MCP remoto conhecido no catálogo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogPreset {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub url: String,
    #[serde(default)]
    pub url_editable: bool,
    pub auth_kind: PresetAuthKind,
    #[serde(default)]
    pub default_scopes: Vec<String>,
    #[serde(default)]
    pub requires_loopback_redirect: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_guide: Option<SetupGuide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<Brand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hangar_app: Option<HangarAppOAuth>,
    /// Fora da lista servida aos clientes; continua resolvível para as integrações já criadas com ele.
    #[serde(default, skip_serializing)]
    pub hidden: bool,
}

/// Retorna todos os presets embutidos no catálogo pronto.
///
/// # Panics
///
/// Entra em pânico somente se o arquivo embutido `catalog.json` estiver corrompido em build.
pub fn catalog() -> &'static [CatalogPreset] {
    CATALOG.get_or_init(|| {
        serde_json::from_str(RAW_CATALOG)
            .expect("catalog.json embutido deve ser um JSON válido de CatalogPreset")
    })
}

/// Catálogo servido aos clientes, sem os presets escondidos, como a pessoa deve segui-lo nesta máquina: no guia de quem exige redirecionamento local, o `<porta>` do
/// texto vira a porta do servidor e `redirect_uri` traz o endereço pronto para copiar. Porta 0 (ainda não ligada)
/// devolve o catálogo como está.
pub fn catalog_for_port(port: u16) -> Vec<CatalogPreset> {
    catalog()
        .iter()
        .filter(|preset| !preset.hidden)
        .cloned()
        .map(|mut preset| {
            if port != 0 && preset.requires_loopback_redirect {
                let uri = crate::oauth::loopback_redirect_uri(Some(&preset.id), port);
                if let Some(guide) = preset.setup_guide.as_mut() {
                    for step in &mut guide.steps {
                        *step = step.replace("<porta>", &port.to_string());
                    }
                    guide.redirect_uri = Some(uri);
                }
            }
            preset
        })
        .collect()
}

/// Marca de uma integração: a do preset dela; sem preset conhecido, a do serviço cujo endereço é o mesmo host ou, se
/// todos os presets daquele domínio têm a mesma marca, o mesmo domínio.
pub fn brand_for(preset: Option<&str>, url: Option<&str>) -> Option<Brand> {
    if let Some(brand) = preset.and_then(find_preset).and_then(|p| p.brand.clone()) {
        return Some(brand);
    }
    let host = url.and_then(host_of)?;
    if let Some(brand) = catalog()
        .iter()
        .filter(|p| host_of(&p.url).as_deref() == Some(host.as_str()))
        .find_map(|p| p.brand.clone())
    {
        return Some(brand);
    }
    let domain = registrable(&host);
    let mut same_domain = catalog()
        .iter()
        .filter(|p| host_of(&p.url).is_some_and(|h| registrable(&h) == domain))
        .map(|p| p.brand.as_ref());
    // Vários presets do mesmo serviço (o Slack antigo e o do app) dividem a marca; serviços diferentes, não.
    let first = same_domain.next()??;
    same_domain.all(|brand| brand == Some(first)).then(|| first.clone())
}

fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()?
        .host_str()
        .map(str::to_ascii_lowercase)
}

// ponytail: últimos dois rótulos, sem lista de sufixos públicos; serve aos domínios do catálogo (`.com`, `.app`, `.dev`).
fn registrable(host: &str) -> String {
    let labels: Vec<&str> = host.rsplit('.').take(2).collect();
    labels.into_iter().rev().collect::<Vec<_>>().join(".")
}

/// Busca um preset do catálogo pelo slug `id`.
pub fn find_preset(id: &str) -> Option<&'static CatalogPreset> {
    catalog().iter().find(|preset| preset.id == id)
}

/// A URL decide, não o `preset`: editar só o rótulo não pode tirar a integração das regras do Google.
pub fn is_google_workspace_client(config: &crate::IntegrationConfig) -> bool {
    let crate::Transport::RemoteHttp { url, .. } = &config.transport else {
        return false;
    };
    matches!(config.auth, crate::AuthConfig::OAuthManualClient { .. })
        && ["google-gmail", "google-drive", "google-calendar"]
            .into_iter()
            .filter_map(find_preset)
            .any(|preset| preset.url.as_str() == url.as_str())
}
