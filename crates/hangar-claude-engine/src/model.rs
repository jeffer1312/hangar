//! Contrato da interface dos mods: o que o Claude Code anuncia, o que os apps pedem e o que a
//! superfície devolve ao ator. Valores medidos com o Claude Code 2.1.289.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// O `requestId` da faixa nos dois modos; nos painéis é o id do painel.
pub const BAND_SITE: &str = "above-prompt";
/// A `key` com que o app de antes da rota `close` fecha o painel `site` pelo `press`.
pub const CLOSE_KEY: &str = "__close__";
/// Um cliente só para todos os aparelhos ligados à sessão (G2). Sem `client_id`, o Claude Code cria
/// um cliente padrão que não sai mais pelo canal (E4).
pub const CLIENT_ID: &str = "hangar";
/// A superfície padrão do protocolo, que os mods já tratam (`Svg` no lugar de `Raster`).
pub const SURFACE: &str = "desktop";
/// Largura para a qual a faixa é pedida; vai no evento como `columns`.
pub const BAND_COLUMNS: u64 = 110;
/// Largura de painel quando o mod não pediu uma.
pub const PANE_COLUMNS: u64 = 60;
/// Teto do nome de mod que os apps e o plugin do Hangar mandam, o mesmo do Python (`PluginPressBody`).
pub const PLUGIN_MAX: usize = 256;
/// Duração do aviso de mod que não traz uma, a mesma do Python (`plugin_bridge`).
pub const TOAST_DEFAULT_MS: u64 = 4000;

/// Sem `isFullscreen`, um viewport com `columns` e `rows` segura todos os painéis (seção Viewport).
pub fn viewport() -> Value {
    json!({"columns": 120, "rows": 40, "isFullscreen": true})
}

/// Item do aviso `ui_panes`. Campos que o Hangar não usa (`close_on_escape`, `hold_toasts`) ficam de fora.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PaneItem {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub plugin: String,
    #[serde(default)]
    pub columns: Option<u64>,
    #[serde(default)]
    pub rows: Option<u64>,
}

impl PaneItem {
    /// O tamanho pedido pelo mod é sugestão (P14): o que ele recebe é o que a superfície manda.
    pub fn columns(&self) -> u64 {
        self.columns.filter(|columns| *columns >= 4).unwrap_or(PANE_COLUMNS)
    }
}

/// Pedido de um app à interface dos mods de uma sessão. Botão e campo vêm com o mod (`plugin`) que os
/// desenhou: a `key` só é única dentro de um mod.
#[derive(Clone, Debug, PartialEq)]
pub enum ModsCall {
    Press { site: String, plugin: String, key: String },
    Close { site: String },
    Show { site: String },
    Input { site: String, plugin: String, key: String, submit: bool, value: String },
}

impl ModsCall {
    pub fn site(&self) -> &str {
        match self {
            Self::Press { site, .. } | Self::Close { site } | Self::Show { site } | Self::Input { site, .. } => site,
        }
    }
}

/// Recusa com código, no formato do `erro()` do Python (`{code, params, msg}`), que o app traduz.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModsError {
    pub code: String,
    pub msg: String,
    pub params: Value,
}

impl ModsError {
    pub fn new(code: &str, msg: &str) -> Self {
        Self { code: code.into(), msg: msg.into(), params: json!({}) }
    }
    pub fn detail(&self) -> Value {
        json!({"code": self.code, "params": self.params, "msg": self.msg})
    }
}

// Os textos de `stale()` e `no_typing()` são os de `messages/pt.json` (fase 1): o app traduz pelo código,
// e a `msg` só aparece em cliente antigo.
pub fn stale() -> ModsError {
    ModsError::new("erro_mod_desenho_vencido", "O mod redesenhou a tela e esse item não está mais nela; tente de novo.")
}
pub fn missing() -> ModsError {
    ModsError::new("erro_mod_botao_inexistente", "Esse item não está mais na tela do mod.")
}
pub fn no_answer() -> ModsError {
    ModsError::new("erro_mod_clique_sem_resposta", "O mod não respondeu a tempo.")
}
pub fn pane_missing() -> ModsError {
    ModsError::new("erro_mod_painel_inexistente", "Esse painel não está mais aberto no mod.")
}
pub fn close_refused() -> ModsError {
    ModsError::new("erro_mod_fechar_recusado", "O mod não deixou fechar o painel.")
}
/// O que a superfície pede ao ator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SurfaceEffect {
    /// Quadro para o Claude Code fora do diário da fila: `ui_*` não muda a conversa. `until`, no relógio da
    /// superfície: a ação no mod (clique, digitação, fechar) não pode chegar depois dele, quando o app já
    /// ouviu que o pedido falhou; o desenho e as leituras vão sem prazo.
    Write { frame: Value, until: Option<f64> },
    /// O `plugin_ui` inteiro, como os apps recebem.
    Publish { data: Value },
    Toast { plugin: String, text: String, timeout_ms: u64 },
    /// O mod copiou um texto (`ui_copy`), já respondido ao Claude Code.
    Copied { plugin: String, text: String },
    /// Resposta ao pedido `token` de um app.
    Reply { token: u64, result: Result<Value, ModsError> },
}
