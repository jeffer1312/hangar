//! Ids das âncoras que o tour, as dicas e o "Mostrar no app" das novidades apontam. O `ancora:` de `docs/novidades/*.md`
//! tem de estar em `ALL` (teste abaixo).

/// Os dois botões de nova sessão (lista e barra de abas): só um aparece por vez.
pub const NEW_SESSION: &str = "new-session";
pub const TUTORIAL_FIRST_CHAT: &str = "tutorial-first-chat";
pub const TUTORIAL_GALLERY: &str = "tutorial-gallery";
pub const TOPBAR_SEARCH: &str = "topbar-search";
/// O botão "?" da barra do topo, que abre o menu de tours.
pub const TOPBAR_TOURS: &str = "topbar-tours";
pub const TOPBAR_PRESENCE: &str = "topbar-presence";
pub const COMPOSER: &str = "composer";
pub const MY_MESSAGES: &str = "my-messages";
pub const COMPOSER_ACCOUNT: &str = "composer-account";
/// O microfone do compositor; o da animação de novidade não registra.
pub const DICTATION_TOGGLE: &str = "dictation-toggle";
pub const CTL_MODE: &str = "ctl-mode";
/// A pílula do modelo, que abre o seletor de modelos.
pub const CTL_MODEL: &str = "ctl-model";
pub const QUEUE_PANEL: &str = "queue-panel";
/// Família das linhas e abas de sessão; a âncora de cada uma é `session_row`.
pub const SESSION_ROW: &str = "session-row";
/// A faixa de hora e copiar sob a última resposta do agente, quando ela é longa.
pub const CITE: &str = "message-cite";
/// O contador de filhas da primeira aba-mãe.
pub const TAB_KIDS: &str = "tab-kids";
pub const RENAME_APPLY: &str = "rename-apply";
/// A primeira risca do marcador de mensagens, com três perguntas ou mais.
pub const RAIL: &str = "message-rail";
pub const COMPOSER_GIT: &str = "composer-git";
/// O "+" da caixa de mensagem: anexar, anexos recentes e comandos.
pub const COMPOSER_ADD: &str = "composer-add";
/// O "⋯" do rodapé da conversa: grupo de trabalho, orquestração e artefatos.
pub const COMPOSER_MORE: &str = "composer-more";
pub const RESOURCE_CATALOG: &str = "settings-resource-catalog";
pub const LIMIT_SWITCH: &str = "settings-limit-switch";
/// O cartão "Onde ele pensa" de Configurações › Assistente.
pub const ASSISTANT_ENGINES: &str = "settings-assistant-engines";
pub const MEMORY_TEAM: &str = "settings-memory-team";
pub const MEMORY_FIRST_PROMPT: &str = "settings-memory-first-prompt";
/// "Procurar a cada mensagem", em Configurações › Memória.
pub const MEMORY_EACH_MESSAGE: &str = "settings-memory-each-message";
pub const MEMORY_SYNC: &str = "settings-memory-sync";
pub const MEMORY_HABITS: &str = "settings-memory-habits";
pub const MEMORY_SEMANTIC: &str = "settings-memory-semantic";
pub const PRIVATE_MEMORY: &str = "settings-private-memory";
pub const SCHEDULED_TASKS: &str = "scheduled-tasks";
/// O selo de relógio da linha ou aba de sessão de tarefa agendada (o da última desenhada).
pub const SCHEDULED_BADGE: &str = "scheduled-badge";
/// O filtro de máquina da tela Tarefas agendadas; só existe com mais de uma máquina.
pub const SCHEDULED_MACHINES: &str = "scheduled-machine-filter";
/// O botão "Nova tarefa" da tela Tarefas agendadas.
pub const SCHEDULED_NEW: &str = "scheduled-new";
pub const PICK_ELEMENT: &str = "browser-pick";
/// A faixa de abas do navegador da sessão.
pub const BROWSER_TABS: &str = "browser-tabs";
/// O botão de downloads da barra do navegador.
pub const BROWSER_DOWNLOADS: &str = "browser-downloads";
/// A linha "O agente usa" da aba Navegador, em sessão de outra máquina.
pub const BROWSER_USE: &str = "browser-use";
/// O botão de destacar o navegador em janela própria.
pub const BROWSER_POPOUT: &str = "browser-popout";
/// O ícone de convites da Empresa na barra do topo (só com convite pendente).
pub const TOPBAR_COMPANY_INVITES: &str = "topbar-company-invites";
/// O selo "pessoa · nível" do par de fora no cabeçalho da conversa.
pub const PAIR_ACCESS: &str = "pair-access";
/// O ícone de Revisões (PR e MR) na barra do topo.
pub const TOPBAR_REVIEWS: &str = "topbar-reviews";
/// A aba Revisão do painel lateral: só existe na sessão com revisão do trabalho.
pub const SIDE_REVIEW: &str = "side-review";
/// A aba Mídia do painel lateral: mídia e arquivos da conversa aberta.
pub const SIDE_MEDIA: &str = "side-media";
/// A aba Perguntas do painel lateral: só existe com pergunta encaixada ou membro do grupo esperando resposta.
pub const SIDE_QUESTIONS: &str = "side-questions";
/// O botão Ações do painel lateral, que abre todos os atalhos.
pub const SIDE_ACTIONS: &str = "side-actions";
/// O e-mail da conta em Ajustes › Connect, com o cadastrar ou trocar.
pub const CONNECT_EMAIL: &str = "connect-email";
/// A lista "Celulares com acesso" em Ajustes › Connect, com cidade e uso de cada um.
pub const CONNECT_PHONES: &str = "connect-phones";

/// O atalho do editor das linhas na barra lateral e na barra de abas.
pub const ROW_LAYOUT: &str = "row-layout";
/// O ⋯ do cabeçalho do primeiro grupo, que edita a etiqueta; só existe com "Cor por grupo".
pub const GROUP_TAG: &str = "group-tag";
/// A faixa de chips de filtro sob a busca da barra lateral; só existe com "Chips de filtro" e algum chip.
pub const FILTER_CHIPS: &str = "filter-chips";
/// A linha da descrição sob o nome, no cabeçalho da conversa; só existe para quem pode escrevê-la.
pub const SESSION_DESCRIPTION: &str = "session-description";
/// A lista dos hooks do Claude no Codex, em Configurações > Harnesses.
pub const CODEX_HOOKS: &str = "codex-hooks";
/// O cartão "Limite semanal" da página Custos: quanto uso vale 1% e 100% do limite de cada conta.
pub const COSTS_WEEK: &str = "costs-week-limit";
pub const COSTS_WEEK_RENEWAL: &str = "costs-week-renewal";
/// O seletor "Lado a lado" / "Limite das contas" do Comparar da página Custos.
pub const COSTS_LIMIT_COMPARE: &str = "costs-limit-compare";
/// A pílula da conta do Google na conversa nova do Antigravity; só existe com uma conta adicional.
pub const CREATE_AGY_ACCOUNT: &str = "create-agy-account";
/// O ícone vivo da marca do Hangar (anéis de memória e CPU do PC), que abre o popover de saúde.
pub const HEALTH_ICON: &str = "hangar-health";
/// O trilho das máquinas à esquerda do popover de saúde; só existe com duas máquinas ou mais.
pub const HEALTH_MACHINES: &str = "hangar-health-machines";
pub const STATUS_TABS: &str = "status-tabs";
/// O player do PC: o cartão da barra cheia, ou o botão do trilho e da faixa de abas que abre o popover.
pub const MUSIC: &str = "music-player";
/// As peças de dentro do popover de saúde.
pub const HEALTH_POPOVER: &[&str] = &[HEALTH_MACHINES];
/// As contas do primeiro agente com mais de uma, no cartão "Contas dos agentes": arrastar muda a ordem.
pub const ACCOUNT_ORDER: &str = "usage-account-order";
/// As peças de dentro do cartão de contas.
pub const USAGE_CARD: &[&str] = &[ACCOUNT_ORDER];
/// "Mudar", no cartão do anel de contexto: o limite em que o Claude compacta sozinho.
pub const COMPACT_LIMIT: &str = "compact-limit";
/// As peças de dentro do cartão do anel de contexto.
pub const RING_CARD: &[&str] = &[COMPACT_LIMIT];
/// Os cartões de quem fala, nos Ajustes do cartão da voz.
pub const VOICE_PROVIDERS: &str = "voice-providers";
/// O lugar da orbe da voz, no pé da lista de sessões ou do painel da direita.
pub const VOICE_ORB: &str = "voice-orb-place";
/// As peças de dentro do cartão da voz.
pub const VOICE_CARD: &[&str] = &[VOICE_PROVIDERS];
/// As peças que só existem no diálogo da Nova sessão.
const CREATE_DIALOG_ONLY: &[&str] = &[NEW_FOLDER, ADD_ROOT];
/// As peças da Nova sessão, que abre num diálogo: as dicas delas aparecem por cima dele.
pub const CREATE_DIALOG: &[&str] = &[NEW_FOLDER, ADD_ROOT, CREATE_AGY_ACCOUNT];
/// As peças de cada painel suspenso; o painel novo com dica entra aqui e no `popup_tip_anchors`. A pílula da conta do
/// Antigravity fica de fora: ela também existe no compositor da conversa nova, sem diálogo.
const POPUPS: &[&[&str]] = &[HEALTH_POPOVER, USAGE_CARD, RING_CARD, VOICE_CARD, CREATE_DIALOG_ONLY];

/// A peça mora dentro de um painel suspenso: some com ele, e na saída dele ainda é desenhada por alguns quadros.
pub fn in_popup(id: &str) -> bool { POPUPS.iter().any(|popup| popup.contains(&id)) }

/// A posição das abas só chega no quadro seguinte ao de abrir o Status. O cartão do Google de um clique só existe
/// quando o servidor o oferece: com o catálogo já carregado sem ele, a novidade sai da fila.
pub(crate) fn dismiss_missing_news(id: &str, status_available: bool, google_card_missing: bool) -> bool {
    matches!(id, MEMORY_SEMANTIC | MEMORY_SYNC | MEMORY_TEAM)
        || (id == STATUS_TABS && !status_available)
        || (id == GOOGLE_APP && google_card_missing)
}

/// A entrada Comandos pesados em Configurações.
pub const HEAVY_COMMANDS: &str = "settings-heavy-commands";
/// A entrada Empresa em Configurações (diretório da equipe e convites no Hangar Connect).
pub const COMPANY: &str = "settings-company";
/// "Enviar foto" em Configurações › Empresa › Como você aparece na empresa.
pub const COMPANY_PHOTO: &str = "settings-company-photo";
/// A entrada Webhooks em Configurações (URLs públicas fixas pelo Hangar Connect e inspetor ao vivo).
pub const WEBHOOKS: &str = "settings-webhooks";
/// A entrada Hangar em outros apps em Configurações.
pub const OUTSIDE_APPS: &str = "outside-apps";
/// "Telas · N", os prints de antes e depois, no painel Contexto › Repositório.
pub const VISUAL_SCREENS: &str = "visual-screens";
/// "Marcar antes" / "Comparar" na barra do navegador da sessão: o par de prints tirado pelo dono.
pub const VISUAL_MARK: &str = "visual-mark";
/// O primeiro cartão de mod da aba Contexto que abre a tela grande.
pub const CONTEXT_CARD: &str = "context-card";
/// Os botões fixos no topo da tela grande do cartão; só registra com algum painel que declarou o seu.
pub const EXPANDED_TOP_ACTIONS: &str = "expanded-top-actions";
/// A fase da mudança de máquina na linha da sessão; só existe enquanto uma sessão muda de máquina.
pub const MACHINE_MOVE: &str = "session-machine-move";
/// A contagem na engrenagem da barra do topo; só existe com alguma diferença entre as máquinas.
pub const MACHINE_DIFFERENCES: &str = "topbar-machine-differences";

/// A marca do alerta de plugin recolhido, no rodapé da conversa ou no canto de baixo; só existe depois de um "Agora não".
pub const EXT_FLOAT_MARK: &str = "ext-float-mark";

/// A galeria de temas da Aparência.
pub const THEMES_GALLERY: &str = "settings-themes";
/// A seção "Encontradas nos seus agentes" da página Integrações; só registra com algum MCP achado.
pub const INTEGRATIONS_FOUND: &str = "settings-integrations-found";
/// O cartão do Slack no catálogo das Integrações, que conecta pelo app do Hangar.
pub const SLACK_APP: &str = "settings-integrations-slack";
/// O cartão do Gmail de um clique no catálogo das Integrações, o primeiro dos três do Google pelo app do Hangar.
pub const GOOGLE_APP: &str = "settings-integrations-google";
/// A seção "Em outras máquinas" da página Integrações; só existe com outra máquina do dono listada.
pub const INTEGRATIONS_REMOTE: &str = "settings-integrations-remote";
/// O botão "Central" na barra do topo; só aparece com a tela inicial Central (Beta) ligada.
pub const TOPBAR_CENTRAL: &str = "topbar-central";
/// O botão "Assistente" na barra do topo, ao lado da Central, com a contagem dos cartões abertos.
pub const TOPBAR_ASSISTANT: &str = "topbar-assistant";
/// O botão "Aparência" no cabeçalho da página do Assistente.
pub const ASSISTANT_LOOK: &str = "assistant-look";
pub const OWN_ASSISTANT: &str = "own-assistant-mode";
/// A caixa de conversa da Central (logo, texto, pasta, máquina, conta e terminal); só existe na tela da Central.
pub const CENTRAL_COMPOSER: &str = "central-composer";
/// O cartão "Mapa da memória" da Central; só existe com a memória ligada num servidor que o conhece.
pub const CENTRAL_MEMORY_MAP: &str = "central-memory-map";
/// O botão ⋯ do cabeçalho da árvore de arquivos, com ignorados pelo Git, editores e gerenciador de arquivos.
pub const TREE_ACTIONS: &str = "tree-actions";
/// O botão "Nova pasta" no rodapé do seletor de pasta da Nova sessão.
pub const NEW_FOLDER: &str = "create-new-folder";
/// O "+" no fim das abas de pastas da Nova sessão, que acrescenta uma pasta de projetos.
pub const ADD_ROOT: &str = "create-add-root";
/// A linha Pastas de projetos em Configurações.
pub const PROJECT_FOLDERS: &str = "settings-project-folders";
pub const SETTINGS_GROUPS: &str = "settings-groups";
/// A entrada Chaves de API em Configurações.
pub const API_KEYS: &str = "settings-api-keys";
/// O topo da lista de modelos da transcrição, em Configurações › Voz.
pub const TRANSCRIPTION_MODELS: &str = "settings-transcription-models";
/// O seletor "Número" de Configurações › WhatsApp: o pessoal e o de agente do Assistente.
pub const WHATSAPP_NUMBERS: &str = "settings-whatsapp-numbers";
/// A entrada Bancada de agentes em Configurações.
pub const BENCH: &str = "settings-bench";
/// A aba Duelo da Bancada de agentes.
pub const BENCH_DUEL: &str = "bench-duel";
/// A caixa do "Fazer um pedido", na aba Duelo.
pub const BENCH_REQUEST: &str = "bench-request";
/// A pílula "Bancada rodando" da barra do topo; só existe com rodada ativa ou interrompida.
pub const TOPBAR_BENCH: &str = "topbar-bench";
/// A lua do modo noite na barra do topo; ligada, a pílula com a hora do fim.
pub const TOPBAR_NIGHT: &str = "topbar-night";
/// A pílula e o painel flutuante da Nova coordenação no canto inferior esquerdo da conversa.
pub const COORD_FLOAT: &str = "coord-float";
/// O grupo de subagentes na conversa, o último desenhado; só existe em conversa que abriu algum.
pub const SUBAGENT_GROUP: &str = "subagent-group";
/// O botão que abre a apresentação do agente; só existe em conversa que tem uma.
pub const PRESENTATION_OPEN: &str = "presentation-open";
pub const ALL: &[&str] = &[NEW_SESSION, VOICE_ORB, TUTORIAL_FIRST_CHAT, TUTORIAL_GALLERY, TOPBAR_SEARCH, TOPBAR_TOURS, TOPBAR_PRESENCE, COMPOSER, MY_MESSAGES, COMPOSER_ACCOUNT, MACHINE_DIFFERENCES, ACCOUNT_ORDER, COMPACT_LIMIT, DICTATION_TOGGLE, CTL_MODE,
    CTL_MODEL, QUEUE_PANEL, SESSION_ROW, CITE, TAB_KIDS, RENAME_APPLY, RAIL, COMPOSER_GIT, COMPOSER_ADD, COMPOSER_MORE, PICK_ELEMENT, RESOURCE_CATALOG, LIMIT_SWITCH, ASSISTANT_ENGINES, PRIVATE_MEMORY, MEMORY_HABITS, MEMORY_SYNC, MEMORY_SEMANTIC, MEMORY_FIRST_PROMPT, MEMORY_EACH_MESSAGE, MEMORY_TEAM, SCHEDULED_TASKS, SCHEDULED_BADGE, SCHEDULED_MACHINES, SCHEDULED_NEW, TOPBAR_REVIEWS,
    SIDE_REVIEW, SIDE_MEDIA, SIDE_QUESTIONS, SIDE_ACTIONS, ROW_LAYOUT, CONNECT_EMAIL, CONNECT_PHONES, GROUP_TAG, FILTER_CHIPS,
    SESSION_DESCRIPTION, BROWSER_TABS, BROWSER_DOWNLOADS, BROWSER_USE, BROWSER_POPOUT, CODEX_HOOKS, CREATE_AGY_ACCOUNT, COSTS_WEEK, COSTS_WEEK_RENEWAL, COSTS_LIMIT_COMPARE, HEALTH_ICON, HEALTH_MACHINES, STATUS_TABS, MUSIC, HEAVY_COMMANDS, COMPANY, COMPANY_PHOTO, WEBHOOKS, OUTSIDE_APPS, CONTEXT_CARD, EXPANDED_TOP_ACTIONS, VISUAL_SCREENS, VISUAL_MARK, THEMES_GALLERY,
    TOPBAR_COMPANY_INVITES, PAIR_ACCESS, MACHINE_MOVE, INTEGRATIONS_FOUND, SLACK_APP, GOOGLE_APP, INTEGRATIONS_REMOTE, TOPBAR_CENTRAL, TOPBAR_ASSISTANT, ASSISTANT_LOOK, OWN_ASSISTANT, CENTRAL_COMPOSER, CENTRAL_MEMORY_MAP, EXT_FLOAT_MARK, TREE_ACTIONS, NEW_FOLDER, ADD_ROOT, PROJECT_FOLDERS, SETTINGS_GROUPS, API_KEYS, TRANSCRIPTION_MODELS, VOICE_PROVIDERS, WHATSAPP_NUMBERS, BENCH, BENCH_DUEL, BENCH_REQUEST, TOPBAR_BENCH, TOPBAR_NIGHT, COORD_FLOAT, SUBAGENT_GROUP, PRESENTATION_OPEN];

/// A linha (ou aba) da sessão `name` da máquina `server`, em qualquer modo de navegação.
pub fn session_row(server: &str, name: &str) -> String { format!("{SESSION_ROW}:{server}::{name}") }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_news_waits_for_layout_but_does_not_block_other_tips_after_leaving() {
        assert!(!dismiss_missing_news(STATUS_TABS, true, false));
        assert!(dismiss_missing_news(STATUS_TABS, false, false));
        assert!(!dismiss_missing_news(HEALTH_ICON, false, true));
        for id in [MEMORY_SEMANTIC, MEMORY_SYNC, MEMORY_TEAM] {
            assert!(dismiss_missing_news(id, false, false));
        }
    }

    #[test]
    fn google_news_waits_for_the_catalog_and_leaves_when_the_card_is_not_served() {
        assert!(!dismiss_missing_news(GOOGLE_APP, true, false));
        assert!(dismiss_missing_news(GOOGLE_APP, true, true));
    }

    #[test]
    fn session_row_carries_server_and_name() {
        assert_eq!(session_row("notebook", "hangar"), "session-row:notebook::hangar");
    }

    /// O `ancora:` do frontmatter de cada novidade e de cada artigo do Manual aponta para uma âncora que o app registra.
    #[test]
    fn every_news_anchor_is_known() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut unknown = Vec::new();
        // O Manual pode ainda não existir num checkout; as novidades sempre existem.
        let manual = std::fs::read_dir(root.join("../docs/manual")).into_iter().flatten();
        for entry in std::fs::read_dir(root.join("../docs/novidades")).unwrap().chain(manual).flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") { continue; }
            let text = std::fs::read_to_string(&path).unwrap();
            // As mesmas regras do `frontmatter` de `crates/hangar-server/src/update_notes`: abertura aparada, fechamento
            // exato e chave aparada.
            let lines: Vec<&str> = text.lines().collect();
            if lines.first().map(|l| l.trim()) != Some("---") { continue; }
            let Some(end) = lines.iter().skip(1).position(|l| *l == "---") else { continue };
            for line in &lines[1..end + 1] {
                let Some((key, value)) = line.split_once(':') else { continue };
                if key.trim() != "ancora" { continue; }
                let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
                if !ALL.contains(&value) { unknown.push(format!("{}: {value}", path.display())); }
            }
        }
        assert!(unknown.is_empty(), "ancora fora de tour::anchors::ALL: {unknown:?}");
    }
}
