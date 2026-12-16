//! Texto de quando delegar a uma filha ligada (lado do pai) e a linha que abre o primeiro prompt da
//! filha. O texto do pai é escrito à mão em cada superfície (descrição do `new_session`, `help.txt` do
//! `hangar-send`, bloco do `CLAUDE.md`): JSON, heredoc e ajuda quebram linha cada um do seu jeito, então
//! o que se confere é a marca `MARKER` que o abre, não o texto inteiro.

/// Abre o texto de quando delegar em toda superfície que o pai lê.
pub const MARKER: &str = "Delegar:";

/// O que a filha ligada precisa saber, depois do nome do pai (`child_prefix`). Sem a linha, a filha
/// manda a resposta final por recado à mão, além da que já volta sozinha.
pub const CHILD: &str = "sua resposta final volta sozinha ao pai; não a mande por `send` nem `hangar-send`. \
Dúvida que trava vira pergunta (AskUserQuestion), que chega ao pai.";

const OPENING: &str = "Você é filha ligada de '";

/// Linha única para o começo do `initial_prompt` da filha ligada a `parent`. Vai no prompt, não no
/// `SessionStart`: o vínculo é gravado depois de o processo subir, e o hook pode rodar antes dele.
pub fn child_prefix(parent: &str) -> String {
    format!("{OPENING}{parent}': {CHILD}")
}

/// O recado à filha que leu `child_prefix` e ficou sem a ligação; `uncertain`: não se sabe se ela vale.
pub fn unlinked_notice(parent: &str, uncertain: bool) -> String {
    let what = if uncertain { "não se confirmou" } else { "não foi feita" };
    // Sem `[painel: …]`: as instruções mandam não responder por causa dele, e aqui a filha precisa agir.
    format!("A ligação com '{parent}' {what}: a sua resposta final não volta sozinha; mande-a a ele por `hangar-send {parent}` (ou a tool `send`).")
}

/// O prompt da filha ligada com a linha dela na frente. Espaço, não quebra de linha: o prompt de uma linha
/// continua de uma linha no pane.
pub fn with_child_prefix(parent: &str, prompt: &str) -> String {
    format!("{} {prompt}", child_prefix(parent))
}

/// `text` sem a linha de `child_prefix` no começo, para resumo e título: sem isso toda filha ligada
/// teria o mesmo começo, e o pedido real ficaria cortado.
pub fn without_child_prefix(text: &str) -> &str {
    let Some((_, tail)) = text.strip_prefix(OPENING).and_then(|rest| rest.split_once("': ")) else { return text };
    tail.strip_prefix(CHILD).map_or(text, str::trim_start)
}
