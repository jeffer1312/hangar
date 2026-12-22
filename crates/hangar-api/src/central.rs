//! Contrato declarativo dos widgets externos e sob demanda da Central (Beta),
//! compartilhado entre o servidor Rust, conectores externos e o cliente desktop nativo.
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

/// Lê decimais via `serde_json::Number` para sobreviver ao buffer de enums etiquetados
/// quando `serde_json/arbitrary_precision` está habilitado no workspace.
fn number_to_finite_f64<E: serde::de::Error>(num: serde_json::Number) -> Result<f64, E> {
    num.as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| E::custom("número decimal inválido ou não finito"))
}

fn deserialize_opt_f64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    let opt = Option::<serde_json::Number>::deserialize(deserializer)?;
    opt.map(number_to_finite_f64).transpose()
}

fn deserialize_f64_vec<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<f64>, D::Error> {
    let nums = Vec::<serde_json::Number>::deserialize(deserializer)?;
    nums.into_iter().map(number_to_finite_f64).collect()
}

/// Tom semântico mapeado para os tokens do tema ativo no cliente.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetTone {
    #[default]
    Neutral,
    Accent,
    Ok,
    Warn,
    Bad,
}

/// Estado de um widget entregue pelo servidor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetStatus {
    #[default]
    Ready,
    Loading,
    Unavailable,
    Error,
}

/// Linha de barra/medidor dentro de um bloco `Meters`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeterRow {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_f64")]
    pub pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub tone: WidgetTone,
}

/// Item de lista clicável ou informativo dentro de um bloco `List`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListItem {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub tone: WidgetTone,
}

/// Célula de estado dentro de um bloco `StatusGrid`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusTile {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub tone: WidgetTone,
}

/// Bloco declarativo renderizado no cliente GPUI sem acoplar o core a integrações específicas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WidgetBlock {
    MetricSpark {
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secondary: Option<String>,
        #[serde(default, deserialize_with = "deserialize_f64_vec")]
        series: Vec<f64>,
        #[serde(default)]
        footer: Vec<String>,
    },
    Meters {
        #[serde(default)]
        items: Vec<MeterRow>,
    },
    List {
        #[serde(default)]
        items: Vec<ListItem>,
    },
    StatusGrid {
        #[serde(default)]
        items: Vec<StatusTile>,
    },
    Notice {
        text: String,
        #[serde(default)]
        tone: WidgetTone,
    },
}

/// Retrato de um widget da Central com metadados de cache/TTL e blocos declarativos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidgetSnapshot {
    pub id: String,
    pub title: String,
    pub source: String,
    #[serde(default)]
    pub plugin: bool,
    #[serde(default)]
    pub status: WidgetStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<i64>,
    #[serde(default)]
    pub ttl_secs: u64,
    #[serde(default)]
    pub stale: bool,
    /// Última tentativa falhou e os blocos são os do último retrato bom; leva a mensagem da falha.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_error: Option<String>,
    #[serde(default)]
    pub blocks: Vec<WidgetBlock>,
}

/// Contexto descoberto localmente em `~/.kube/config` (nunca consultado até ser selecionado).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct K8sContextOption {
    pub name: String,
    #[serde(default)]
    pub current: bool,
}

/// Tamanho de um cartão na grade Bento 2D (colunas × linhas).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSpan {
    pub cols: u8,
    pub rows: u8,
}

impl WidgetSpan {
    pub const fn new(cols: u8, rows: u8) -> Self {
        Self { cols, rows }
    }
}

/// Perfil salvo de widgets, layout Bento 2D e filtros da Central (Beta).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CentralProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub k8s_selected: Vec<String>,
    #[serde(default = "default_trending_since")]
    pub trending_since: String,
    #[serde(default)]
    pub widget_order: Vec<String>,
    #[serde(default)]
    pub hidden_widgets: Vec<String>,
    #[serde(default)]
    pub widget_spans: BTreeMap<String, WidgetSpan>,
    /// Densidade desejada de colunas (`0` = automático pela largura; `4`, `6` ou `8` quando couber).
    #[serde(default)]
    pub grid_columns: u8,
    /// Atalhos fixos da nova conversa neste perfil, na ordem em que foram salvos.
    #[serde(default)]
    pub shortcuts: Vec<CentralShortcut>,
}

/// Teto de atalhos fixos por perfil: o servidor recusa acima dele e o app esconde o "+".
pub const MAX_SHORTCUTS: usize = 12;

/// Combinação salva da nova conversa: pasta, máquina, agente, conta, modelo, esforço e modo.
/// Campo ausente fica no padrão da tela ao aplicar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CentralShortcut {
    /// Vazio no pedido: o servidor gera.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub cwd: String,
    /// Endereço normalizado da máquina, a mesma chave da lista de sessões do app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    pub provider: String,
    /// Pasta da conta Claude, conta Codex ou conta Google do Antigravity, como a tela de criar manda.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `terminal` ou `headless`; só para os agentes que têm os dois.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
}

/// Pedido para renomear um perfil salvo em `PUT /api/central/config`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CentralProfileRename {
    pub id: String,
    pub name: String,
}

/// Resposta de `GET /api/central/widgets`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CentralWidgetsResponse {
    #[serde(default)]
    pub widgets: Vec<WidgetSnapshot>,
    #[serde(default)]
    pub k8s_contexts: Vec<K8sContextOption>,
    #[serde(default)]
    pub k8s_selected: Vec<String>,
    #[serde(default = "default_trending_since")]
    pub trending_since: String,
    #[serde(default)]
    pub widget_order: Vec<String>,
    #[serde(default)]
    pub hidden_widgets: Vec<String>,
    #[serde(default)]
    pub widget_spans: BTreeMap<String, WidgetSpan>,
    #[serde(default)]
    pub grid_columns: u8,
    #[serde(default)]
    pub active_profile_id: String,
    #[serde(default)]
    pub profiles: Vec<CentralProfile>,
    /// Indica se os widgets nativos já tiveram sua visibilidade migrada do cliente para `hidden_widgets` por perfil.
    #[serde(default)]
    pub native_visibility_migrated: bool,
    /// Por que a configuração gravada não se leu: a tela está no padrão e nada do que mudar se grava.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_error: Option<String>,
}

/// Corpo de `PUT /api/central/config`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CentralConfigPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub k8s_selected: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trending_since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget_order: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_widgets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget_spans: Option<BTreeMap<String, WidgetSpan>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_columns: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename_profile: Option<CentralProfileRename>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_layout: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_visibility_migrated: Option<bool>,
    /// Atalho a salvar no perfil ativo; combinação igual a um que já existe não duplica.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_shortcut: Option<CentralShortcut>,
    /// Id do atalho a tirar do perfil ativo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_shortcut: Option<String>,
    /// Perfil em que o atalho entra ou sai; sem ele, o ativo. Outro aparelho pode ter trocado o ativo no meio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut_profile: Option<String>,
}

fn default_trending_since() -> String {
    "daily".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tagged_blocks_deserialize_non_canonical_decimals_from_str_and_value() {
        let raw = r#"{
            "id": "w1",
            "title": "Widget",
            "source": "test",
            "status": "ready",
            "blocks": [
                { "kind": "metric_spark", "value": "3", "series": [1.0, 2.00, 0, 3.50] },
                { "kind": "meters", "items": [{ "label": "CPU", "value": "42%", "pct": 42.50 }] }
            ]
        }"#;

        let from_str: WidgetSnapshot = serde_json::from_str(raw).unwrap();
        let val: serde_json::Value = serde_json::from_str(raw).unwrap();
        let from_val: WidgetSnapshot = serde_json::from_value(val).unwrap();
        assert_eq!(from_str, from_val);

        match &from_str.blocks[0] {
            WidgetBlock::MetricSpark { series, .. } => assert_eq!(series, &[1.0, 2.0, 0.0, 3.5]),
            other => panic!("bloco inesperado: {other:?}"),
        }
        match &from_str.blocks[1] {
            WidgetBlock::Meters { items } => assert_eq!(items[0].pct, Some(42.5)),
            other => panic!("bloco inesperado: {other:?}"),
        }
    }
}
