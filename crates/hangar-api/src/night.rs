//! Modo noite: o retrato de uma máquina (`GET /api/night`), o pedido de ligar e o relatório da volta. Horas em segundos
//! desde a época. Os textos de `kind` são chaves que cada app traduz; comando, pergunta e resumo vêm como estão.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightView {
    pub on: bool,
    pub id: Option<String>,
    pub started_at: Option<f64>,
    pub ends_at: Option<f64>,
    /// O relógio da máquina: o app conta o que falta por ele, não pelo relógio do aparelho.
    pub now: f64,
    /// As sessões do dono nesta máquina; as de convidado nunca vêm.
    pub sessions: Vec<NightSession>,
    /// O relatório mais novo que ninguém abriu ainda.
    pub unseen: Option<String>,
    /// O modo acabou e o relatório ainda está sendo montado.
    pub closing: bool,
    /// Vem com `closing`: a última tentativa de montar o relatório falhou, e desligar encerra sem ele.
    pub closing_failed: bool,
    /// Todas podem mesclar, inclusive as que abrirem depois; `can_merge` de cada sessão segue dizendo a escolha dela.
    /// Ausente no servidor que não conhece a chave.
    pub merge_all: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightSession {
    pub name: String,
    pub included: bool,
    pub can_merge: bool,
    /// Quando a pergunta aberta segue sem o dono; ausente sem pergunta que o servidor possa responder.
    pub deadline: Option<f64>,
    /// A pergunta aberta tem uma opção recomendada em cada item; senão a sessão é que decide.
    pub recommended: bool,
}

/// Corpo de `POST /api/night`: liga, ou troca a hora e as listas com o modo ligado.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NightStart {
    /// O mesmo em todas as máquinas da noite: é por ele que o app junta os relatórios.
    pub id: String,
    pub ends_at: f64,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub can_merge: Vec<String>,
    /// Ausente no app que não conhece a chave: a noite em curso fica com a que tem.
    #[serde(default)]
    pub merge_all: Option<bool>,
    /// Só uma máquina manda o aviso do fim.
    #[serde(default)]
    pub notify: bool,
    /// Os nomes que o app viu: a sessão que mudou de nome depois disso fica como estava.
    #[serde(default)]
    pub known: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightReport {
    pub id: String,
    pub started_at: f64,
    pub ended_at: f64,
    pub seen: bool,
    pub waiting: Vec<NightWaiting>,
    pub choices: Vec<NightChoice>,
    pub finished: Vec<NightFinished>,
    /// Sessões que seguiam trabalhando quando o modo acabou.
    pub working: Vec<String>,
}

/// O que ficou esperando o dono.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightWaiting {
    pub id: String,
    /// A chave da sessão, que segue o rename.
    pub key: String,
    pub session: String,
    /// `merge`, `eas`, `delete`, `force_push`, `restart`, `window`, `message`, `vault`, `mode`, `question`,
    /// `permission` ou `secret`.
    pub kind: String,
    pub detail: String,
    /// O arquivo ou a branch da ação, quando é um só: o app diz "Apagar x" no lugar do tipo.
    pub target: Option<String>,
    pub pr: Option<NightPr>,
    pub at: f64,
    /// O dono já autorizou por aqui.
    pub resolved: bool,
    /// A sessão não está mais na lista; ausente quando o servidor não soube dizer. Só na resposta, nunca no disco.
    pub closed: Option<bool>,
    /// O id da conversa: é por ele que se abre a da sessão que fechou.
    pub conversation: Option<String>,
}

impl NightWaiting {
    /// Só o tipo desta lista se autoriza no relatório: o desconhecido fica sem botão. Pergunta, permissão e senha se
    /// respondem na própria sessão.
    pub fn can_authorize(&self) -> bool {
        !self.resolved && matches!(self.kind.as_str(), "merge" | "eas" | "delete" | "force_push" | "restart" | "window" | "message" | "vault")
    }
}

/// Uma pergunta que seguiu sem o dono.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightChoice {
    pub id: String,
    pub key: String,
    pub session: String,
    pub at: f64,
    pub question: String,
    /// A opção seguida; ausente quando a própria sessão decidiu.
    pub answer: Option<String>,
    pub options: Vec<String>,
    pub changed_to: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightFinished {
    pub key: String,
    pub session: String,
    pub summary: String,
    pub pr: Option<NightPr>,
    /// A consulta do PR falhou ou passou do prazo: `pr` vazio não quer dizer que não há PR.
    pub pr_unchecked: bool,
    /// Os dois como em `NightWaiting`.
    pub closed: Option<bool>,
    pub conversation: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightPr {
    pub number: u64,
    /// `open`, `merged` ou `closed`.
    pub state: String,
    pub pipeline: Option<String>,
    pub url: String,
}

const ANSWER: &str = "[hangar] O dono deixou combinado: ";
/// A marca das conversas gravadas antes da atual.
const OLD_ANSWER: &str = "[hangar] Resposta do modo noite";

/// Fala em nome do dono, que deu a resposta ao ligar o modo. A marca é para o servidor: sem ela o resultado da filha não
/// voltaria ao pai, e a sessão contaria como respondida por ele agora.
pub fn answer(reply: &str) -> String { format!("{ANSWER}{reply}") }

pub fn is_answer(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with(ANSWER) || text.starts_with(OLD_ANSWER)
}

/// Corpo de `POST /api/night/reports`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum NightAction {
    Seen { id: String },
    Authorize { id: String, item: String },
    Change { id: String, item: String, answer: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_recognized_in_old_and_new_conversations() {
        assert!(is_answer(&answer("1A")) && is_answer("[hangar] Resposta do modo noite, não do dono; não libera o que espera por ele: 1A"));
        assert!(!is_answer("1A") && !is_answer("[hangar] Modo noite ligado: x"));
    }

    #[test]
    fn only_the_known_kinds_are_authorized_from_the_report() {
        let waiting = |kind: &str| NightWaiting { kind: kind.into(), ..NightWaiting::default() };
        assert!(waiting("merge").can_authorize() && waiting("vault").can_authorize());
        for kind in ["question", "permission", "secret", "mode", "tipo_novo", ""] { assert!(!waiting(kind).can_authorize(), "{kind}"); }
        assert!(!NightWaiting { resolved: true, ..waiting("merge") }.can_authorize());
    }
}
