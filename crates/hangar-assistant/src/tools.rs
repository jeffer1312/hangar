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
