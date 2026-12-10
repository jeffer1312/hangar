//! Janelas flutuantes dos plugins externos (`ui.float.v1`): o que o cliente publica pelo canal IPC e o retrato que o
//! servidor manda aos aparelhos no evento `floats` da lista. Um tipo só dos dois lados.
use serde::{Deserialize, Serialize};

/// Tipo da janela: `alert` recolhe para a marca do rodapé ao ser dispensado; `news` some.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Alert,
    News,
}

/// Gravidade da janela e de cada item; a ordem das variantes é a da gravidade (`ok` < `info` < `warn` < `err`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Ok,
    #[default]
    Info,
    Warn,
    Err,
}

/// Peso visual do botão.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Variant {
    Primary,
    #[default]
    Ghost,
    Text,
}

/// Linha de uma janela que agrupa vários problemas.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub severity: Severity,
}

/// Botão da janela: o clique volta ao cliente que publicou como evento `float.action`, ou, com `session`, abre a sessão.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub variant: Variant,
    /// Sessão da máquina que publicou: o clique a abre no app, sem voltar ao cliente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// Janela publicada por um cliente do canal; vale para a máquina, não para uma sessão.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spec {
    pub id: String,
    pub kind: Kind,
    #[serde(default)]
    pub severity: Severity,
    /// Texto da barra da janela; sem ele, o `plugin_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub actions: Vec<Action>,
    #[serde(default = "default_true")]
    pub dismissible: bool,
    /// Texto do botão que dispensa; sem ele, o do Hangar ("Agora não" no alerta, "Dispensar" na novidade).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismiss_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_close_ms: Option<u64>,
    /// Liga o indicador de andamento no ícone (ex.: "Corrigindo").
    #[serde(default)]
    pub busy: bool,
}

/// Janela aberta no retrato: a publicada, de quem e se a pessoa a dispensou (o alerta vira a marca do rodapé).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Float {
    pub plugin: String,
    #[serde(flatten)]
    pub spec: Spec,
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub updated_at: f64,
}

/// Aviso que o Hangar mostra pelo cliente que sumiu do canal; `restart` diz se há comando de reinício declarado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Absent {
    pub plugin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub since: f64,
    #[serde(default)]
    pub restart: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_label: Option<String>,
    #[serde(default)]
    pub restarting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_error: Option<String>,
    /// A sessão do agente que o "Corrigir com o agente" do aviso abriu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_session: Option<String>,
}

/// Retrato da máquina no evento `floats`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Board {
    #[serde(default)]
    pub floats: Vec<Float>,
    #[serde(default)]
    pub absent: Vec<Absent>,
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_orders_from_ok_to_err() {
        assert!(Severity::Ok < Severity::Info && Severity::Info < Severity::Warn && Severity::Warn < Severity::Err);
    }

    #[test]
    fn float_reads_the_spec_fields_at_the_top_level() {
        let board: Board = serde_json::from_value(serde_json::json!({
            "floats": [{"plugin": "p", "id": "x", "kind": "alert", "severity": "warn", "title": "T", "dismissed": true, "updated_at": 2.0}],
        })).unwrap();
        let float = &board.floats[0];
        assert_eq!((float.plugin.as_str(), float.spec.id.as_str(), float.spec.kind, float.spec.severity), ("p", "x", Kind::Alert, Severity::Warn));
        assert!(float.dismissed && float.spec.dismissible);
        assert!(board.absent.is_empty());
    }

    #[test]
    fn action_reads_the_session_it_opens() {
        let spec: Spec = serde_json::from_value(serde_json::json!({
            "id": "x", "kind": "alert", "title": "Corrigindo",
            "actions": [
                {"id": "sessao", "label": "Ver sessão", "variant": "primary", "session": "pmedico-ajuda-1234"},
                {"id": "abrir", "label": "Abrir painel"},
            ],
        })).unwrap();
        assert_eq!(spec.actions[0].session.as_deref(), Some("pmedico-ajuda-1234"));
        assert_eq!(spec.actions[1].session, None);
        assert!(serde_json::to_value(&spec.actions[1]).unwrap().get("session").is_none());
    }
}
