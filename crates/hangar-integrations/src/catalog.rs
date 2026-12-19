//! Catálogo declarativo de integrações MCP prontas para conexão rápida.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::model::BuiltinService;

const RAW_CATALOG: &str = include_str!("catalog.json");

/// Segredo do cliente "Desktop app" do Google do Hangar, posto pelo CI no build de release: o repositório é público
/// e o segredo não entra no git. Build sem ele não oferece o login de um clique do Google.
const GOOGLE_CLIENT_SECRET: Option<&str> = option_env!("HANGAR_GOOGLE_CLIENT_SECRET");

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

/// OAuth do app público do Hangar no provedor, com PKCE S256. Com `service`, serviço nativo (Slack: sem segredo,
/// retorno pelo esquema `hangar://` dos apps); sem ele, provedor OAuth padrão falando com o MCP remoto do preset.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HangarAppOAuth {
    /// Serviço nativo que a integração criada por este preset usa; `None` = `RemoteHttp` no endereço do preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<BuiltinService>,
    pub client_id: String,
    pub authorize_url: String,
    pub token_url: String,
    pub redirect_uri: String,
    /// Parâmetro da URL de autorização que leva os escopos (o Slack pede `user_scope` para token de usuário).
    pub scope_param: String,
    pub scopes: Vec<String>,
    /// Segredo do cliente instalado, só sem `service`; vem do build, nunca do JSON, e nunca sai numa resposta.
    #[serde(skip)]
    pub client_secret: Option<String>,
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
    /// Vídeo curto (HTTPS) que mostra a configuração; os clientes o abrem no navegador antes dos passos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_minutes: Option<u32>,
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
    /// Família que os clientes mostram num cartão só (ex.: `google`), em vez de soltos na grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Nome do serviço dentro do cartão da família, sem o "(projeto próprio)".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    /// Fora da grade de adicionar dos clientes; continua servido para quem edita uma integração já criada com ele.
    #[serde(default)]
    pub hidden: bool,
}

impl std::fmt::Debug for HangarAppOAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HangarAppOAuth")
            .field("service", &self.service)
            .field("client_id", &self.client_id)
            .field("authorize_url", &self.authorize_url)
            .field("token_url", &self.token_url)
            .field("redirect_uri", &self.redirect_uri)
            .field("scope_param", &self.scope_param)
            .field("scopes", &self.scopes)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "<oculto>"))
            .finish()
    }
}

/// Retorna todos os presets embutidos no catálogo pronto, com o segredo do build no app do Hangar no Google.
///
/// # Panics
///
/// Entra em pânico somente se o arquivo embutido `catalog.json` estiver corrompido em build.
pub fn catalog() -> &'static [CatalogPreset] {
    CATALOG.get_or_init(|| {
        let mut presets: Vec<CatalogPreset> = serde_json::from_str(RAW_CATALOG)
            .expect("catalog.json embutido deve ser um JSON válido de CatalogPreset");
        let secret = GOOGLE_CLIENT_SECRET.map(str::trim).filter(|secret| !secret.is_empty());
        for app in presets.iter_mut().filter_map(|preset| preset.hangar_app.as_mut()) {
            if is_google_app(app) {
                app.client_secret = secret.map(str::to_owned);
            }
        }
        presets
    })
}

/// Catálogo servido aos clientes, com o guia de redirecionamento local na porta do servidor (porta 0: como está).
pub fn catalog_for_port(port: u16) -> Vec<CatalogPreset> {
    served_presets(catalog(), port)
}

/// O app do Hangar no Google: o cliente "Desktop app", que exige o segredo do build e dá o e-mail pelo userinfo.
pub(crate) fn is_google_app(app: &HangarAppOAuth) -> bool {
    crate::oauth::is_google_accounts_url(&app.authorize_url)
}

/// Se o catálogo servido traz o preset: o app do Hangar no Google só quando o build tem o segredo do cliente.
pub fn is_served(preset: &CatalogPreset) -> bool {
    preset.hangar_app.as_ref().is_none_or(|app| !is_google_app(app) || app.client_secret.is_some())
}

/// [`is_served`] pelo `id` do preset; `false` para preset que o catálogo não tem.
pub fn serves_preset(id: &str) -> bool {
    find_preset(id).is_some_and(is_served)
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

fn served_presets(presets: &[CatalogPreset], port: u16) -> Vec<CatalogPreset> {
    presets
        .iter()
        .filter_map(|preset| {
            if !is_served(preset) {
                return None;
            }
            let mut setup_guide = preset.setup_guide.clone();
            if port != 0
                && preset.requires_loopback_redirect
                && let Some(guide) = setup_guide.as_mut()
            {
                for step in &mut guide.steps {
                    *step = step.replace("<porta>", &port.to_string());
                }
                guide.redirect_uri = Some(crate::oauth::loopback_redirect_uri(Some(&preset.id), port));
            }
            // Campo a campo para o segredo do cliente nunca ser copiado. O app sem serviço nativo (Google) sai sem
            // `hangar_app`: o desktop publicado exige `service` nele e derrubaria o catálogo inteiro.
            Some(CatalogPreset {
                id: preset.id.clone(),
                name: preset.name.clone(),
                category: preset.category.clone(),
                description: preset.description.clone(),
                url: preset.url.clone(),
                url_editable: preset.url_editable,
                auth_kind: preset.auth_kind,
                default_scopes: preset.default_scopes.clone(),
                requires_loopback_redirect: preset.requires_loopback_redirect,
                setup_guide,
                brand: preset.brand.clone(),
                hangar_app: preset.hangar_app.as_ref().filter(|app| app.service.is_some()).cloned(),
                group: preset.group.clone(),
                short_name: preset.short_name.clone(),
                hidden: preset.hidden,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gmail_app_with(secret: Option<&str>) -> CatalogPreset {
        let mut preset = find_preset("google-gmail-app").expect("preset google-gmail-app").clone();
        preset.hangar_app.as_mut().expect("app do Hangar").client_secret = secret.map(str::to_owned);
        preset
    }

    #[test]
    fn served_standard_hangar_app_goes_without_hangar_app_and_without_the_secret() {
        let served = served_presets(&[gmail_app_with(Some("segredo-de-teste"))], 8765);
        assert_eq!(served.len(), 1);
        assert_eq!(served[0].auth_kind, PresetAuthKind::OAuthHangarApp);
        assert_eq!(served[0].hangar_app, None);
        let raw = serde_json::to_string(&served).expect("serializar");
        assert!(!raw.contains("segredo-de-teste") && !raw.contains("\"hangar_app\""), "{raw}");
    }

    #[test]
    fn served_catalog_drops_the_standard_hangar_app_when_the_build_has_no_secret() {
        assert!(served_presets(&[gmail_app_with(None)], 8765).is_empty());
        let slack = find_preset("slack-app").expect("preset slack-app").clone();
        let served = served_presets(&[slack], 8765);
        assert_eq!(
            served[0].hangar_app.as_ref().and_then(|app| app.service),
            Some(BuiltinService::Slack),
            "o Slack não precisa de segredo e continua com o app do Hangar"
        );
    }

    #[test]
    fn hangar_app_secret_is_never_serialized_nor_read_from_json() {
        let app = gmail_app_with(Some("segredo-de-teste")).hangar_app.expect("app do Hangar");
        let encoded = serde_json::to_value(&app).expect("serializar");
        assert!(encoded.get("client_secret").is_none(), "{encoded}");
        assert!(encoded.get("service").is_none(), "sem serviço nativo, o campo não sai");
        let mut with_secret = encoded;
        with_secret["client_secret"] = "vindo-do-json".into();
        let decoded: HangarAppOAuth = serde_json::from_value(with_secret).expect("ler");
        assert_eq!(decoded.client_secret, None, "o segredo só vem do build");
        assert!(!format!("{app:?}").contains("segredo-de-teste"));
    }

    #[test]
    fn standard_hangar_apps_are_google_and_get_the_build_secret_only() {
        let secret = GOOGLE_CLIENT_SECRET.map(str::trim).filter(|secret| !secret.is_empty());
        for preset in catalog() {
            let Some(app) = preset.hangar_app.as_ref() else { continue };
            // O login escolhe o transporte por `service` e o segredo por `is_google_app`: os dois têm de concordar.
            assert_eq!(app.service.is_none(), is_google_app(app), "{}", preset.id);
            let expected = if is_google_app(app) { secret } else { None };
            assert_eq!(app.client_secret.as_deref(), expected, "{}", preset.id);
        }
    }
}
