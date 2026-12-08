//! Contrato declarativo dos widgets externos e sob demanda da Central (Beta),
//! compartilhado entre o servidor Rust, conectores externos e o cliente desktop nativo.
use serde::{Deserialize, Serialize};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
        #[serde(default)]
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
}

fn default_trending_since() -> String {
    "daily".to_owned()
}
