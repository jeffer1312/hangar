//! O que a outra máquina aceita receber, dito na resposta da oferta, e se a conversa inteira cabe nisso.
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
    /// Põe na pasta os arquivos fora do git e junta numa pasta só as sessões que dividiam uma na origem.
    #[serde(default)]
    pub files: bool,
}

impl Intake {
    pub fn here(free_bytes: Option<u64>) -> Self { Self { part_bytes: PART_BYTES, max_bytes: MAX_WHOLE_BYTES, free_bytes, files: true } }

    /// O campo `package` da resposta da oferta.
    pub fn of(answer: &Value) -> Option<Self> {
        serde_json::from_value::<Self>(answer["package"].clone()).ok().filter(|intake| (1..=PART_BYTES).contains(&intake.part_bytes))
    }
}

/// O maior pacote do git que a outra máquina recebe.
pub fn git_ceiling(intake: Option<&Intake>) -> u64 { intake.map_or(MAX_PACKAGE_BYTES, |intake| intake.max_bytes) }

/// O pacote, o conteúdo aberto e a cópia na worktree, que pode morar em outro disco.
const FILE_COPIES: u64 = 3;

/// Lá ficam juntos o pacote, que pode não encolher, e o conteúdo aberto; o git ainda vira objetos e pasta.
fn needed(git: u64, conversation: u64) -> u64 { git.saturating_mul(4).saturating_add(conversation.saturating_mul(2)) }

/// Quanto cabe lá de arquivos fora do git, além do git e da conversa; `None`: ela não os recebe.
pub fn files_room(intake: Option<&Intake>, git: u64, conversation: u64) -> Option<u64> {
    let intake = intake.filter(|intake| intake.files)?;
    let ceiling = intake.max_bytes.saturating_sub(git.saturating_add(conversation));
    Some(intake.free_bytes.map_or(ceiling, |free| ceiling.min(free.saturating_sub(needed(git, conversation)) / FILE_COPIES)))
}

/// Quanto o git precisa encolher para ir com a conversa; zero = já cabe, `None` = a conversa sozinha não cabe.
pub fn git_excess(intake: Option<&Intake>, git: u64, conversation: u64) -> Option<u64> {
    let ceiling = git_ceiling(intake).checked_sub(conversation)?;
    let room = match intake.and_then(|intake| intake.free_bytes) {
        Some(free) => ceiling.min(free.checked_sub(conversation.saturating_mul(2))? / 4),
        None => ceiling,
    };
    Some(git.saturating_sub(room))
}

/// Por que o pacote não vai inteiro, pelo tamanho antes de compactar; `None` = cabe.
fn too_big(intake: Option<&Intake>, git: u64, conversation: u64, files: u64) -> Option<SummaryReason> {
    let bytes = git.saturating_add(conversation).saturating_add(files);
    let Some(intake) = intake else { return (bytes > MAX_PACKAGE_BYTES).then_some(SummaryReason::PeerOutdated) };
    if bytes > intake.max_bytes { return Some(SummaryReason::TooBig); }
    let needed = needed(git, conversation).saturating_add(files.saturating_mul(FILE_COPIES));
    intake.free_bytes.is_some_and(|free| free < needed).then_some(SummaryReason::NoSpace)
}

/// Como a conversa vai, por harness (`base`) e pelo que cabe lá: a prévia e o pacote decidem por aqui.
pub fn fitted(base: ConversationMode, intake: Option<&Intake>, git: u64, conversation: u64, files: u64) -> ConversationMode {
    if base != ConversationMode::Native { return base; }
    too_big(intake, git, conversation, files).map_or(base, ConversationMode::Summary)
}

/// A pessoa escolheu arquivos e a outra máquina não os recebe.
pub fn files_refusal(intake: Option<&Intake>, any: bool) -> Option<(&'static str, &'static str)> {
    (any && !intake.is_some_and(|intake| intake.files)).then_some(("machine_move_files_outdated", "a outra máquina ainda não recebe arquivos fora do git; atualize-a"))
}

/// O git e os arquivos escolhidos, que não têm versão menor, já não cabem lá: `(código, mensagem)` da recusa.
pub fn git_refusal(intake: Option<&Intake>, git: u64, files: u64) -> Option<(&'static str, &'static str)> {
    if let Some(refusal) = files_refusal(intake, files > 0) { return Some(refusal); }
    Some(match too_big(intake, git, 0, files)? {
        SummaryReason::NoSpace => ("machine_move_no_space", "as mudanças e os arquivos não cabem no disco da outra máquina"),
        _ => ("machine_move_package_too_big", "as mudanças e os arquivos passam do que a outra máquina recebe"),
    })
}

/// Cabeçalhos e enchimento por arquivo no `tar`, com folga para nome longo.
const TAR_ENTRY: u64 = 4096;

/// O que as peças da conversa, pelo tamanho de cada uma, ocupam no pacote antes de compactar.
pub fn pieces_bytes(sizes: impl IntoIterator<Item = u64>) -> u64 { sizes.into_iter().map(|bytes| bytes + TAR_ENTRY).sum() }
