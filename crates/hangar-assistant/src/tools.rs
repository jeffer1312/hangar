//! As tools do Hangar que a rodada do Assistente recebe e o que cada uma faz: o servidor decide por aqui o que age
//! direto ou vira cartão, e as linhas da rodada (`steps`) o que conta como ação.

/// O que uma tool do Hangar faz na rodada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HangarToolKind {
    Read,
    Act,
    /// Lê texto de terceiros: o que a rodada fizer depois pode ter vindo dele.
    External,
}

/// As tools do Hangar que a rodada recebe. As de fora pedem uma sessão que chama (navegador, grupo, cofre, memória do
/// projeto, interromper a própria filha) ou já existem no próprio Assistente (integrações). Conversa de outra sessão,
/// arquivo (inclusive nome de arquivo e de branch) e busca na frota trazem o que essas sessões leram da web, de e-mail
/// ou do Slack: contam como terceiros. As `help_*` rodam o `ppc help-pm` desta máquina: a PM é texto de outras pessoas.
const HANGAR_TOOLS: [(&str, HangarToolKind); 21] = [
    ("sessions", HangarToolKind::Read), ("machines", HangarToolKind::Read), ("hangar_help", HangarToolKind::Read),
    ("new_session", HangarToolKind::Act), ("send", HangarToolKind::Act), ("close_session", HangarToolKind::Act),
    ("session_rename", HangarToolKind::Act), ("session_description", HangarToolKind::Act), ("scheduled_tasks", HangarToolKind::Act),
    ("session_read", HangarToolKind::External), ("fleet_search", HangarToolKind::External), ("remote_read", HangarToolKind::External),
    ("remote_list", HangarToolKind::External), ("remote_status", HangarToolKind::External),
    ("whatsapp_chats", HangarToolKind::External), ("whatsapp_read", HangarToolKind::External), ("whatsapp_search", HangarToolKind::External),
    ("help_search", HangarToolKind::External), ("help_get", HangarToolKind::External), ("help_create", HangarToolKind::Act),
    ("help_comment", HangarToolKind::Act),
];

/// O que a chamada faz; `None` = não é tool do Hangar. `action` é o argumento de mesmo nome: listar a agenda só lê.
#[must_use]
pub fn hangar_tool_kind(name: &str, action: Option<&str>) -> Option<HangarToolKind> {
    let kind = HANGAR_TOOLS.iter().find(|(tool, _)| *tool == name)?.1;
    Some(if name == "scheduled_tasks" && action == Some("list") { HangarToolKind::Read } else { kind })
}

/// Trecho mais curto que isso casaria com quase qualquer mensagem do dono.
const OWNER_QUOTE_MIN: usize = 8;

/// O verbo que a ordem do dono precisa ter para cada ação: o trecho citado tem de mandar fazer, não só falar do assunto
/// ("qual sessão travou no slack?" não manda escrever no Slack nem abrir sessão). `integration_write` vale para a
/// escrita numa integração, que também precisa do nome dela (`mentions`).
#[must_use]
pub fn order_words(tool: &str) -> &'static [&'static str] {
    match tool {
        "assistant_memory_save" => &["salva ", "salve ", "salvar ", "guarda ", "guarde ", "guardar ", "anota ", "anote ", "anotar ", "grava ", "grave ", "gravar "],
        "send" | "integration_write" => &["manda ", "mande ", "mandar ", "envia ", "envie ", "enviar ", "avisa ", "avise ", "avisar ", "responde ", "responda ",
            "responder ", "posta ", "poste ", "postar ", "publica ", "publique ", "publicar ", "escreve ", "escreva ", "escrever "],
        "new_session" => &["abre ", "abra ", "abrir ", "cria ", "crie ", "criar ", "inicia ", "inicie ", "iniciar "],
        "close_session" => &["fecha ", "feche ", "fechar ", "encerra ", "encerre ", "encerrar "],
        "session_rename" => &["renomeia ", "renomeie ", "renomear ", "muda o nome", "troca o nome", "mude o nome", "troque o nome"],
        "session_description" => &["muda a descrição", "troca a descrição", "atualiza a descrição", "mude a descrição", "troque a descrição"],
        "scheduled_tasks" => &["agende ", "agendar ", "agenda pra", "agenda para", "me lembra ", "me lembre ", "cancela a tarefa", "apaga a tarefa"],
        "help_create" => &["cria ", "crie ", "criar ", "abre ", "abra ", "abrir ", "registra ", "registre ", "registrar "],
        "help_comment" => &["comenta ", "comente ", "comentar ", "responde ", "responda ", "responder ", "escreve ", "escreva ", "escrever "],
        _ => &[],
    }
}

/// O trecho cita uma destas palavras (o nome da integração), sem diferença de caixa.
#[must_use]
pub fn mentions(quote: &str, words: &[String]) -> bool {
    let quote = quote.to_lowercase();
    words.iter().any(|word| quote.contains(&word.to_lowercase()))
}

/// A ordem que o modelo cita (`owner_request`) está, palavra por palavra, numa mensagem que o dono escreveu e a rodada
/// responde, e fala da ação (`words`): só aí o que age sai direto depois de ler texto de terceiros. Caixa e espaços não
/// contam.
#[must_use]
pub fn owner_asked(quote: &str, owner_texts: &[String], words: &[&str]) -> bool {
    let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let quote = plain(quote);
    // Espaço antes e o do fim de cada verbo: palavra inteira ("posta" não casa em "resposta"), também no começo e no fim.
    let padded = format!(" {quote} ");
    quote.chars().count() >= OWNER_QUOTE_MIN
        && words.iter().any(|word| padded.contains(&format!(" {}", word.to_lowercase())))
        && owner_texts.iter().any(|text| plain(text).contains(&quote))
}
