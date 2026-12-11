//! Contrato genérico e versionado de mensagens do canal IPC externo.
//!
//! O protocolo não conhece consumidores específicos pelo nome; a evolução entre versões do servidor
//! e dos clientes acontece por `protocol` e negociação de `capabilities`.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use hangar_api::ext_float::{
    Action as FloatAction, Item as FloatItem, Kind as FloatKind, Severity as FloatSeverity, Spec as FloatSpec,
    Variant as ActionVariant,
};

/// Versão atual do protocolo do canal IPC externo.
pub const PROTOCOL_VERSION: u32 = 1;

/// Capacidades anunciadas pelo servidor no handshake `registered`.
pub const SERVER_CAPABILITIES: &[&str] = &[
    "ui.strip.v1",
    "ui.context_card.v1",
    "ui.panel.v1",
    // Ações de painel (e pílulas de lista) com `url` e `copy`: o cliente que vê esta capacidade troca o link em texto por botão.
    "ui.panel.link.v1",
    // `top_action` no contrato do painel: botão fixo no topo da tela grande do cartão (abre direto ou menu de itens).
    "ui.panel.top_action.v1",
    "ui.tasks.v1",
    "ui.toast",
    "ui.float.v1",
    // `session` nas ações da janela flutuante: o clique abre a sessão no app, sem `float.action` ao cliente.
    "ui.float.session.v1",
];

/// Classificação do aviso enviado por plugin externo: apenas `action_error` e `blocked` chegam à tela;
/// `info` (padrão) vai apenas ao diário/log, seguindo a regra de não poluir a interface com status transitórios.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastKind {
    #[default]
    Info,
    ActionError,
    Blocked,
}

/// Política de precedência entre UI externa e mods nativos da mesma sessão (`plugin_id`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiPolicy {
    /// Só exibe a UI externa quando a sessão não tem mod nativo ativo para o mesmo `plugin_id`.
    #[default]
    FallbackWhenNoNative,
    /// Permite que a UI externa prevaleça sobre o mod nativo quando ambos existirem.
    PreferExternal,
}

/// Painel publicado por um serviço local externo (mesmo formato de `TerminalPane`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExternalPane {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "default_placement")]
    pub placement: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u64>,
    #[serde(default)]
    pub tree: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Resumo de sessão enviado no snapshot inicial e em eventos `session.*` (sem texto da conversa).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle_id: Option<String>,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub state: String,
    pub headless: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default)]
    pub native_plugins: Vec<String>,
}

/// Resumo de grupo ativo enviado no snapshot inicial e em eventos `group.changed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupSummary {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default)]
    pub members: Vec<String>,
}

/// Metadados gravados em `~/.hangar/run/ext-channel.json` para descoberta local.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiscoveryInfo {
    pub version: u32,
    pub transport: String,
    pub address: String,
    pub pid: u32,
    pub started_at: f64,
}

/// Aviso que o Hangar mostra por conta própria quando o cliente fica fora do canal além do prazo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbsenceNotice {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Comando que o botão de reiniciar roda, sem shell; o primeiro item é um caminho absoluto.
    #[serde(default)]
    pub restart: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_label: Option<String>,
}

/// Mensagens enviadas pelo assinante externo para o servidor Hangar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Register {
        protocol: u32,
        token: String,
        client_id: String,
        plugin_id: String,
        #[serde(default)]
        subscribe: Vec<String>,
        #[serde(default)]
        capabilities: Vec<String>,
        #[serde(default)]
        ui_policy: UiPolicy,
        #[serde(default)]
        last_seq: Option<u64>,
        /// Aviso que o Hangar mostra sozinho quando este cliente some do canal (`ui.float.v1`).
        #[serde(default)]
        absence: Option<AbsenceNotice>,
    },
    UiPublish {
        session: String,
        #[serde(default)]
        above: Option<Value>,
        #[serde(default)]
        context_card: Option<Value>,
        #[serde(default)]
        panes: Option<Vec<ExternalPane>>,
        #[serde(default)]
        shown_id: Option<String>,
        #[serde(default)]
        caps: Option<Vec<String>>,
    },
    UiClear {
        session: String,
    },
    UiToast {
        session: String,
        text: String,
        #[serde(default)]
        timeout_ms: Option<u64>,
        #[serde(default)]
        kind: ToastKind,
    },
    /// Janela flutuante da máquina (`ui.float.v1`): publicar de novo o mesmo `id` atualiza.
    UiFloat(FloatSpec),
    /// Tira a janela flutuante `id` deste cliente.
    UiFloatClear {
        id: String,
    },
    /// Troca (ou retira, com `null`) o aviso de ausência declarado no `register`.
    Absence {
        #[serde(default)]
        absence: Option<AbsenceNotice>,
    },
    Ping {
        #[serde(default)]
        ts: Option<u64>,
    },
    #[serde(other)]
    Unknown,
}

/// Mensagens enviadas pelo servidor Hangar para o assinante externo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Registered {
        protocol: u32,
        server_capabilities: Vec<String>,
        seq: u64,
        resync: bool,
        sessions: Vec<SessionSummary>,
        groups: Vec<GroupSummary>,
    },
    Event {
        seq: u64,
        event: String,
        payload: Value,
    },
    Pong {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ts: Option<u64>,
    },
    Error {
        code: String,
        message: String,
    },
}

fn default_placement() -> String {
    "inline".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_client_message_deserializes_gracefully() {
        let raw = r#"{"type":"future_feature_v9","data":123}"#;
        let parsed: ClientMessage = serde_json::from_str(raw).expect("forward compat");
        assert_eq!(parsed, ClientMessage::Unknown);
    }

    #[test]
    fn server_announces_panel_link_actions() {
        // Contrato com os clientes: com esta capacidade, ações de painel podem levar `url` e `copy`.
        assert!(SERVER_CAPABILITIES.contains(&"ui.panel.link.v1"));
    }

    #[test]
    fn server_announces_panel_top_action() {
        // Contrato com os clientes: com esta capacidade, o contrato do painel pode levar `top_action`.
        assert!(SERVER_CAPABILITIES.contains(&"ui.panel.top_action.v1"));
    }

    #[test]
    fn ui_float_parses_with_defaults() {
        let raw = r#"{"type":"ui_float","id":"health","kind":"alert","title":"Atenção"}"#;
        let parsed: ClientMessage = serde_json::from_str(raw).expect("ui_float");
        let ClientMessage::UiFloat(spec) = parsed else { panic!("esperava UiFloat, veio {parsed:?}") };
        assert_eq!(spec.kind, FloatKind::Alert);
        assert_eq!(spec.severity, FloatSeverity::Info);
        assert!(spec.dismissible);
        assert!(spec.items.is_empty() && spec.actions.is_empty());
    }

    #[test]
    fn register_defaults_to_fallback_policy() {
        let raw = r#"{"type":"register","protocol":1,"token":"t","client_id":"c1","plugin_id":"p1"}"#;
        let parsed: ClientMessage = serde_json::from_str(raw).expect("register");
        match parsed {
            ClientMessage::Register { ui_policy, subscribe, capabilities, last_seq, .. } => {
                assert_eq!(ui_policy, UiPolicy::FallbackWhenNoNative);
                assert!(subscribe.is_empty());
                assert!(capabilities.is_empty());
                assert_eq!(last_seq, None);
            }
            other => panic!("esperava Register, veio {other:?}"),
        }
    }
}
