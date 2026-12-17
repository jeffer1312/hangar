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
/// ou do Slack: contam como terceiros.
const HANGAR_TOOLS: [(&str, HangarToolKind); 17] = [
    ("sessions", HangarToolKind::Read), ("machines", HangarToolKind::Read), ("hangar_help", HangarToolKind::Read),
    ("new_session", HangarToolKind::Act), ("send", HangarToolKind::Act), ("close_session", HangarToolKind::Act),
    ("session_rename", HangarToolKind::Act), ("session_description", HangarToolKind::Act), ("scheduled_tasks", HangarToolKind::Act),
    ("session_read", HangarToolKind::External), ("fleet_search", HangarToolKind::External), ("remote_read", HangarToolKind::External),
    ("remote_list", HangarToolKind::External), ("remote_status", HangarToolKind::External),
    ("whatsapp_chats", HangarToolKind::External), ("whatsapp_read", HangarToolKind::External), ("whatsapp_search", HangarToolKind::External),
];

/// O que a chamada faz; `None` = não é tool do Hangar. `action` é o argumento de mesmo nome: listar a agenda só lê.
#[must_use]
pub fn hangar_tool_kind(name: &str, action: Option<&str>) -> Option<HangarToolKind> {
    let kind = HANGAR_TOOLS.iter().find(|(tool, _)| *tool == name)?.1;
    Some(if name == "scheduled_tasks" && action == Some("list") { HangarToolKind::Read } else { kind })
}

/// Trecho mais curto que isso casaria com quase qualquer mensagem do dono.
const OWNER_QUOTE_MIN: usize = 8;

/// As palavras que a ordem do dono precisa ter para cada ação: o trecho citado tem de falar da ação, não basta ser
/// uma frase qualquer dele ("bom dia" não manda salvar nada). A integração usa o nome dela (`integration_words`).
#[must_use]
pub fn order_words(tool: &str) -> &'static [&'static str] {
    match tool {
        "assistant_memory_save" => &["memória", "memoria", "lembr", "guard", "salv", "anot", "grav"],
        "send" => &["manda", "mande", "envia", "envie", "avisa", "avise", "respond", "fala", "fale", "diz", "diga", "pergunt", "pede", "peça", "peca"],
        "new_session" => &["sessão", "sessao", "abre", "abra", "abrir", "cria", "crie", "inicia", "começa", "comeca"],
        "close_session" => &["fecha", "feche", "encerr"],
        "session_rename" => &["nome", "renome"],
        "session_description" => &["descri"],
        "scheduled_tasks" => &["agend", "lembr", "tarefa", "todo dia", "toda semana", "amanhã", "amanha"],
        _ => &[],
    }
}

/// A ordem que o modelo cita (`owner_request`) está, palavra por palavra, numa mensagem que o dono escreveu e a rodada
/// responde, e fala da ação (`words`): só aí o que age sai direto depois de ler texto de terceiros. Caixa e espaços não
/// contam.
#[must_use]
pub fn owner_asked(quote: &str, owner_texts: &[String], words: &[&str]) -> bool {
    let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let quote = plain(quote);
    quote.chars().count() >= OWNER_QUOTE_MIN
        && words.iter().any(|word| quote.contains(&word.to_lowercase()))
        && owner_texts.iter().any(|text| plain(text).contains(&quote))
}
