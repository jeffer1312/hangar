//! O que a outra máquina aceita receber, dito na resposta da oferta, e se a conversa inteira cabe nisso.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::git::MAX_PACKAGE_BYTES;
use crate::mode::{ConversationMode, SummaryReason};

/// Cada pedaço cabe num pedido curto: a rede que cai no meio repete só ele.
pub const PART_BYTES: u64 = 16 * 1024 * 1024;
/// Teto do que vai, antes de compactar.
pub const MAX_WHOLE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// B que recebe o pacote compactado e em partes. A versão que não o diz só lê o `tar` cru até `MAX_PACKAGE_BYTES`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intake {
    pub part_bytes: u64,
    pub max_bytes: u64,
    /// Livre no disco de lá; `None` quando ela não soube dizer.
    #[serde(default)]
    pub free_bytes: Option<u64>,
}

impl Intake {
    pub fn here(free_bytes: Option<u64>) -> Self { Self { part_bytes: PART_BYTES, max_bytes: MAX_WHOLE_BYTES, free_bytes } }

    /// O campo `package` da resposta da oferta.
    pub fn of(answer: &Value) -> Option<Self> {
        serde_json::from_value::<Self>(answer["package"].clone()).ok().filter(|intake| (1..=PART_BYTES).contains(&intake.part_bytes))
    }
}

/// O maior pacote do git que a outra máquina recebe.
pub fn git_ceiling(intake: Option<&Intake>) -> u64 { intake.map_or(MAX_PACKAGE_BYTES, |intake| intake.max_bytes) }

/// Por que o pacote não vai inteiro, pelo tamanho antes de compactar; `None` = cabe.
fn too_big(intake: Option<&Intake>, git: u64, conversation: u64) -> Option<SummaryReason> {
    let bytes = git.saturating_add(conversation);
    let Some(intake) = intake else { return (bytes > MAX_PACKAGE_BYTES).then_some(SummaryReason::PeerOutdated) };
    if bytes > intake.max_bytes { return Some(SummaryReason::TooBig); }
    // Lá ficam juntos o pacote e o conteúdo aberto; o git, que já vem comprimido, ainda vira objetos e pasta.
    let needed = git.saturating_mul(4).saturating_add(conversation).saturating_add(conversation / 2);
    intake.free_bytes.is_some_and(|free| free < needed).then_some(SummaryReason::NoSpace)
}

/// Como a conversa vai, por harness (`base`) e pelo que cabe lá: a prévia e o pacote decidem por aqui.
pub fn fitted(base: ConversationMode, intake: Option<&Intake>, git: u64, conversation: u64) -> ConversationMode {
    if base != ConversationMode::Native { return base; }
    too_big(intake, git, conversation).map_or(base, ConversationMode::Summary)
}

/// O git sozinho já não cabe lá: `(código, mensagem)` da recusa.
pub fn git_refusal(intake: Option<&Intake>, git: u64) -> Option<(&'static str, &'static str)> {
    Some(match too_big(intake, git, 0)? {
        SummaryReason::NoSpace => ("machine_move_no_space", "as mudanças não cabem no disco da outra máquina"),
        _ => ("machine_move_package_too_big", "as mudanças passam do que a outra máquina recebe"),
    })
}

/// Cabeçalhos e enchimento por arquivo no `tar`, com folga para nome longo.
const TAR_ENTRY: u64 = 4096;

/// O que as peças da conversa ocupam no pacote antes de compactar.
pub fn pieces_bytes(pieces: &[(String, PathBuf)]) -> u64 {
    pieces.iter().map(|(_, file)| std::fs::metadata(file).map_or(0, |meta| meta.len()) + TAR_ENTRY).sum()
}
