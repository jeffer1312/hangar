import { EachMessageAnimation, FirstPromptAnimation, MemoryHabitsAnimation, MemorySyncAnimation, PrivateMemoryAnimation, SemanticSearchAnimation, TeamDecisionAnimation } from './PrivateMemoryAnimation';
import { KimiPermissionsAnimation } from './kimi-permissions-animation';
import { AssistantEnginesAnimation } from './AssistantEnginesAnimation';
import { PresentationAnimation } from './PresentationAnimation';
import { VisualPageAnimation } from './VisualPageAnimation';
import { ScheduledTasksAnimation } from './ScheduledTasksAnimation';
import { ScheduledHiddenAnimation } from './ScheduledHiddenAnimation';
import { ScheduledSessionAnimation } from './ScheduledSessionAnimation';
import { ScheduledWebhookAnimation } from './ScheduledWebhookAnimation';
import { ScheduledMachinesAnimation } from './ScheduledMachinesAnimation';
import { ReviewsAnimation } from './reviews-animation';
import { SlackAppAnimation } from './SlackAppAnimation';
import { GoogleAppAnimation } from './GoogleAppAnimation';
import { RemoteIntegrationsAnimation } from './RemoteIntegrationsAnimation';
import { AccountOrderAnimation } from './AccountOrderAnimation';
import type { ComponentType } from 'react';
import { AutoReportAnimation } from './AutoReportAnimation';
import { CompanyPhotosAnimation } from './CompanyPhotosAnimation';
import { ClaudeNoticesAnimation } from './ClaudeNoticesAnimation';
import { ClaudeProvidersAnimation } from './ClaudeProvidersAnimation';
import { CliproxyWizardAnimation } from './CliproxyWizardAnimation';
import { SpeedChoiceAnimation } from './SpeedChoiceAnimation';
import { ProxyUpdateAnimation } from './ProxyUpdateAnimation';
import { AdoptProxyAnimation } from './AdoptProxyAnimation';
import { AntigravityAnimation, OpenCodeAnimation } from './AntigravityAnimation';
import { AntigravityTermsAnimation } from './AntigravityTermsAnimation';
import { AntigravityExtraAccountAnimation } from './AntigravityExtraAccountAnimation';
import { NoticeActionsAnimation } from './NoticeActionsAnimation';
import { CodexActivityAnimation } from './CodexActivityAnimation';
import { ComputerStepsAnimation } from './ComputerStepsAnimation';
import { CompactIdleAnimation } from './CompactIdleAnimation';
import { CompactLimitAnimation } from './CompactLimitAnimation';
import { WorkingOrbAnimation } from './WorkingOrbAnimation';
import { LiveLineAnimation } from './LiveLineAnimation';
import { ToolSummaryAnimation } from './ToolSummaryAnimation';
import { DesktopToolLookAnimation } from './DesktopToolLookAnimation';
import { ConnectAnimation } from './ConnectAnimation';
import { DrawerRedoAnimation } from './DrawerRedoAnimation';
import { ConnectSignInAnimation } from './ConnectSignInAnimation';
import { ConnectEmailAnimation } from './ConnectEmailAnimation';
import { ConnectRemoveComputerAnimation } from './ConnectRemoveComputerAnimation';
import { ConnectDevicesAnimation } from './ConnectDevicesAnimation';
import { ConversationGalleryAnimation } from './ConversationGalleryAnimation';
import { DreamAnimation } from './DreamAnimation';
import { FolderBranchAnimation } from './FolderBranchAnimation';
import { GitPanelAnimation } from './GitPanelAnimation';
import { HideFromListAnimation } from './HideFromListAnimation';
import { ImageRevealAnimation } from './ImageRevealAnimation';
import { LoginPasswordAnimation } from './LoginPasswordAnimation';
import { NoProjectAnimation } from './NoProjectAnimation';
import { PluginsAnimation } from './PluginsAnimation';
import { RenameSuggestionAnimation } from './RenameSuggestionAnimation';
import { SleepHiddenAnimation } from './SleepHiddenAnimation';
import { SessionVaultAnimation } from './SessionVaultAnimation';
import { TagsPlateAnimation } from './TagsPlateAnimation';
import { SettingsGroupsAnimation } from './SettingsGroupsAnimation';
import { AppearanceSectionsAnimation } from './AppearanceSectionsAnimation';
import { UpdatesManualAnimation } from './UpdatesManualAnimation';
import { VaultAnimation } from './VaultAnimation';
import { WorktreeFreshAnimation } from './WorktreeFreshAnimation';
import { SessionSettingsAnimation } from './SessionSettingsAnimation';
import { StatusAnimation } from './StatusAnimation';
import { HealthIconAnimation } from './HealthIconAnimation';
import { MachineRailAnimation } from './MachineRailAnimation';
import { WorkReviewAnimation } from './WorkReviewAnimation';
import { WhatsAppReadonlyAnimation } from './WhatsAppReadonlyAnimation';
import { WhatsAppDraftAnimation } from './WhatsAppDraftAnimation';
import { PortsAnimation } from './PortsAnimation';
import { TelemetryConsentAnimation } from './TelemetryConsentAnimation';
import { PlacementSuggestAnimation } from './PlacementSuggestAnimation';
import { AutoContinueAnimation } from './AutoContinueAnimation';
import { ResourceCatalogAnimation } from './resource-catalog-animation';
import { LinkedChildrenAnimation } from './LinkedChildrenAnimation';
import { TourAnimation } from './TourAnimation';
import { ToursByAreaAnimation } from './ToursByAreaAnimation';
import { RowLayoutAnimation } from './RowLayoutAnimation';
import { GroupTagsAnimation } from './GroupTagsAnimation';
import { SessionDescriptionAnimation } from './SessionDescriptionAnimation';
import { LimitSwitchAnimation } from './LimitSwitchAnimation';
import { LetteredAnswersAnimation } from './LetteredAnswersAnimation';
import { SessionMenuAnimation } from './SessionMenuAnimation';
import { SessionOrderAnimation } from './SessionOrderAnimation';
import { SessionTreeAnimation } from './SessionTreeAnimation';
import { WeekLimitAnimation } from './WeekLimitAnimation';
import { CostsRenewalAnimation } from './CostsRenewalAnimation';
import { CostsLimitAnimation } from './CostsLimitAnimation';
import { CompanyConnectAnimation } from './CompanyConnectAnimation';
import { VisualCardDismissAnimation } from './VisualCardDismissAnimation';
import { VisualScreensAnimation } from './VisualScreensAnimation';
import { CompanyInvitesBarAnimation } from './CompanyInvitesBarAnimation';
import { PairAccessLevelAnimation } from './PairAccessLevelAnimation';
import { WebhooksConnectAnimation } from './WebhooksConnectAnimation';
import { MachineMoveAnimation } from './MachineMoveAnimation';
import { AgentMcpsAnimation } from './AgentMcpsAnimation';
import { NewFolderRootAnimation } from './NewFolderRootAnimation';
import { PendingQuestionPillAnimation } from './PendingQuestionPillAnimation';
import { ApiKeysAnimation } from './ApiKeysAnimation';
import { LoginExpiringAnimation } from './LoginExpiringAnimation';
import { NewCoordinationAnimation } from './NewCoordinationAnimation';
import { NightModeAnimation } from './NightModeAnimation';
import { AssistantAnimation } from './AssistantAnimation';
import { AgentCallAnimation, AgentNumberAnimation } from './AgentNumberAnimation';
import { BenchAnimation } from './BenchAnimation';
import { BenchDuelAnimation } from './BenchDuelAnimation';
import { BenchRequestAnimation } from './BenchRequestAnimation';
import { ModelMentionAnimation } from './ModelMentionAnimation';
import { ActivityScreenAnimation } from './ActivityScreenAnimation';
import { TranscriptionModelsAnimation } from './TranscriptionModelsAnimation';
import { VoiceOrbAnimation } from './VoiceOrbAnimation';
import { VoiceProvidersAnimation } from './VoiceProvidersAnimation';
import { ShareIntoAnimation } from './ShareIntoAnimation';
import { MainMachineAnimation } from './MainMachineAnimation';
import { AssistantLookAnimation } from './AssistantLookAnimation';
import { NewChatMenusAnimation } from './NewChatMenusAnimation';
import { OutsideAppsAnimation } from './OutsideAppsAnimation';
import { HeavyCommandsAnimation } from './HeavyCommandsAnimation';

// Miniaturas feitas dos componentes reais (ex.: src/chat/ComposerField.tsx) entram aqui pelo nome da novidade.
const animations: Record<string, ComponentType<{ width: number }>> = {
  'api-keys': ApiKeysAnimation,
  assistente: AssistantAnimation,
  'numero-de-agente': AgentNumberAnimation,
  'ligacao-do-assistente': AgentCallAnimation,
  'kimi-permissions': KimiPermissionsAnimation,
  'limite-semanal': WeekLimitAnimation,
  'custos-desde-renovacao': CostsRenewalAnimation,
  'custos-limite-contas': CostsLimitAnimation,
  'assistente-motores': AssistantEnginesAnimation,
  'ajustes-sessao-abas': SessionSettingsAnimation,
  antigravity: AntigravityAnimation,
  opencode: OpenCodeAnimation,
  'termos-antigravity': AntigravityTermsAnimation,
  'antigravity-outra-conta': AntigravityExtraAccountAnimation,
  'provedores-do-claude': ClaudeProvidersAnimation,
  'revisoes-mobile': ReviewsAnimation,
  'scheduled-tasks': ScheduledTasksAnimation,
  'tarefas-agendadas-ocultas': ScheduledHiddenAnimation,
  'sessao-da-tarefa-agendada': ScheduledSessionAnimation,
  'tarefa-por-webhook': ScheduledWebhookAnimation,
  'tarefas-de-todas-as-maquinas': ScheduledMachinesAnimation,
  'adormecer-ocultas': SleepHiddenAnimation,
  'avisos-do-claude': ClaudeNoticesAnimation,
  'acoes-dos-avisos': NoticeActionsAnimation,
  'settings-groups': SettingsGroupsAnimation,
  'appearance-sections': AppearanceSectionsAnimation,
  'atualizacoes-e-manual': UpdatesManualAnimation,
  'branch-no-celular': FolderBranchAnimation,
  'painel-git-do-celular': GitPanelAnimation,
  'cliproxy-assistente': CliproxyWizardAnimation,
  'velocidade-ultra-fast': SpeedChoiceAnimation,
  'atualizar-cliproxy': ProxyUpdateAnimation,
  'entregar-cliproxy': AdoptProxyAnimation,
  'cofre-de-senhas': VaultAnimation,
  'codex-atividade': CodexActivityAnimation,
  'compactar-parada': CompactIdleAnimation,
  'limite-do-autocompact': CompactLimitAnimation,
  'bolinha-do-trabalho': WorkingOrbAnimation,
  'linha-ao-vivo': LiveLineAnimation,
  'resumo-das-ferramentas': ToolSummaryAnimation,
  'estilo-claude-desktop': DesktopToolLookAnimation,
  'etiquetas-maquina-conta': TagsPlateAnimation,
  'galeria-da-conversa': ConversationGalleryAnimation,
  'hangar-connect': ConnectAnimation,
  'gaveta-do-celular': DrawerRedoAnimation,
  'entrar-pelo-connect': ConnectSignInAnimation,
  'email-do-connect': ConnectEmailAnimation,
  'connect-remover-computador': ConnectRemoveComputerAnimation,
  'aparelhos-do-connect': ConnectDevicesAnimation,
  'login-usuario-senha': LoginPasswordAnimation,
  'ocultar-da-lista': HideFromListAnimation,
  'plugins-do-claude': PluginsAnimation,
  'relatorio-automatico': AutoReportAnimation,
  'revisao-do-trabalho': WorkReviewAnimation,
  'revelacao-imagem': ImageRevealAnimation,
  'pedido-na-sessao': SessionVaultAnimation,
  'sem-projeto': NoProjectAnimation,
  'sonho-da-memoria': DreamAnimation,
  'private-memory': PrivateMemoryAnimation,
  'memory-team': TeamDecisionAnimation,
  'memory-each-message': EachMessageAnimation,
  'memory-first-prompt': FirstPromptAnimation,
  'memory-habits': MemoryHabitsAnimation,
  'memory-sync': MemorySyncAnimation,
  'memory-semantic': SemanticSearchAnimation,
  'sugestao-de-nome': RenameSuggestionAnimation,
  'tela-de-status': StatusAnimation,
  'saude-do-hangar': HealthIconAnimation,
  'saude-outras-maquinas': MachineRailAnimation,
  'worktree-atualizada': WorktreeFreshAnimation,
  'whatsapp-somente-leitura': WhatsAppReadonlyAnimation,
  'whatsapp-draft': WhatsAppDraftAnimation,
  'portas-da-sessao': PortsAnimation,
  'contagens-anonimas': TelemetryConsentAnimation,
  'maquina-sugerida': PlacementSuggestAnimation,
  'continuar-depois-da-queda': AutoContinueAnimation,
  'skills-mcp': ResourceCatalogAnimation,
  'filhas-ligadas': LinkedChildrenAnimation,
  'tour-no-celular': TourAnimation,
  'tours-por-area': ToursByAreaAnimation,
  'linhas-das-sessoes-celular': RowLayoutAnimation,
  'grupos-cores-etiquetas': GroupTagsAnimation,
  'descricao-da-sessao': SessionDescriptionAnimation,
  'troca-automatica-agentes': LimitSwitchAnimation,
  'letras-clicaveis': LetteredAnswersAnimation,
  'menus-do-celular': SessionMenuAnimation,
  'ordem-manual': SessionOrderAnimation,
  'arvore-das-sessoes': SessionTreeAnimation,
  'ordem-das-contas': AccountOrderAnimation,
  'empresa-connect': CompanyConnectAnimation,
  'antes-e-depois-da-tela': VisualScreensAnimation,
  'apresentacao-do-agente': PresentationAnimation,
  'comparacao-em-pagina': VisualPageAnimation,
  'dispensar-cartao-visual': VisualCardDismissAnimation,
  'company-invites-bar': CompanyInvitesBarAnimation,
  'fotos-da-empresa': CompanyPhotosAnimation,
  'pair-access-level': PairAccessLevelAnimation,
  'webhooks-connect': WebhooksConnectAnimation,
  'continuar-em-outra-maquina': MachineMoveAnimation,
  'levar-o-grupo': MachineMoveAnimation,
  'mcps-dos-agentes': AgentMcpsAnimation,
  'slack-um-clique': SlackAppAnimation,
  'google-um-clique': GoogleAppAnimation,
  'integracoes-entre-maquinas': RemoteIntegrationsAnimation,
  'nova-pasta-raiz': NewFolderRootAnimation,
  'pergunta-na-pilula': PendingQuestionPillAnimation,
  'aviso-login-vencendo': LoginExpiringAnimation,
  'bancada-de-agentes': BenchAnimation,
  'duelo-de-layout': BenchDuelAnimation,
  'fazer-um-pedido': BenchRequestAnimation,
  'nova-coordenacao': NewCoordinationAnimation,
  'modo-noite': NightModeAnimation,
  'modelo-com-arroba': ModelMentionAnimation,
  'atividade-do-celular': ActivityScreenAnimation,
  'computer-steps': ComputerStepsAnimation,
  'modelos-transcricao': TranscriptionModelsAnimation,
  'voz-codex-ou-google': VoiceProvidersAnimation,
  'orbe-da-voz': VoiceOrbAnimation,
  'compartilhar-para-o-hangar': ShareIntoAnimation,
  'maquina-principal': MainMachineAnimation,
  'assistente-do-seu-jeito-celular': AssistantLookAnimation,
  'menus-da-conversa-nova': NewChatMenusAnimation,
  'apps-de-fora': OutsideAppsAnimation,
  'comandos-pesados': HeavyCommandsAnimation,
};

export const animationFor = (name: string | null): ComponentType<{ width: number }> | null =>
  name ? animations[name] ?? null : null;
