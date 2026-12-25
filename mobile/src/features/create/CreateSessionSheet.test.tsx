// @vitest-environment happy-dom
import { act, createElement, forwardRef, StrictMode, useEffect, useImperativeHandle, useRef, useState, type ReactNode } from 'react';
import { createRoot as createReactRoot, type Root } from 'react-dom/client';
import { Keyboard } from 'react-native';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const calls = vi.hoisted(() => ({
  roots: vi.fn(), scan: vi.fn(), sessions: vi.fn(), configs: vi.fn(), engines: vi.fn(), save: vi.fn(), addRoot: vi.fn(),
  appState: 'active', appListeners: new Set<(state: string) => void>(), focused: true,
  startDictation: vi.fn(), stopDictation: vi.fn(), transcribe: vi.fn(),
  activeId: 'server-b', startPending: null as Promise<void> | null,
  target: null as null | { id: string; label: string; baseUrl: string; token: string },
  accounts: vi.fn(),
  providers: vi.fn(), defaults: vi.fn(), config: vi.fn(), me: vi.fn(),
  saveDefaults: vi.fn(), claudeDefaults: vi.fn(), applyDefault: vi.fn(),
  mutate: vi.fn(),
  contextFetch: vi.fn(),
  models: vi.fn(),
  agentModels: vi.fn(),
  prepare: vi.fn(),
  preparation: vi.fn(),
  create: vi.fn(),
  prewarm: vi.fn(),
  releasePrewarm: vi.fn(),
  send: vi.fn(),
  upload: vi.fn(),
  history: vi.fn(),
  archives: vi.fn(),
  resume: vi.fn(),
  replace: vi.fn(),
  alert: vi.fn(),
  dismiss: null as null | (() => void),
  pickerActive: 0,
  pickerPeak: 0,
  pickerHistory: [] as number[],
  cotas: [] as unknown[],
  suggestion: null as null | { path: string },
  worktrees: vi.fn(),
  branches: vi.fn(),
  commands: vi.fn(),
  agy: vi.fn(),
  agyMode: null as string | null,
  placement: vi.fn(),
  ruleOffer: vi.fn(),
  // O que o aparelho "guardou" na chave pedida; undefined cai no localStorage do teste.
  saved: (_key: string): string | undefined => undefined,
}));
const server = { id: 'server-b', label: 'Servidor B', baseUrl: 'https://b.local', token: 'token-b' };

vi.mock('@lodev09/react-native-true-sheet', () => ({ TrueSheet: forwardRef(function NativeSheet({ children, onDidDismiss }: {
  children: ReactNode; onDidDismiss?: () => void;
}, ref) {
  const [visible, setVisible] = useState(false);
  useImperativeHandle(ref, () => ({ present: async () => { setVisible(true); }, dismiss: async () => { setVisible(false); onDidDismiss?.(); } }));
  return visible ? createElement('div', null, children) : null;
}) }));
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('sonner-native', () => ({ toast: Object.assign(() => {}, { success: () => {}, error: () => {}, dismiss: () => {} }), Toaster: () => null }));

vi.mock('expo-router', () => ({
  useRouter: () => ({ replace: calls.replace }),
  useFocusEffect: (callback: () => void | (() => void)) => useEffect(() => calls.focused ? callback() : undefined, [callback, calls.focused]),
}));
vi.mock('react-native', async (original) => {
  const actual = await original<typeof import('react-native')>();
  return {
  ...actual,
  AppState: {
    get currentState() { return calls.appState; },
    addEventListener: (_event: string, listener: (state: string) => void) => {
      calls.appListeners.add(listener);
      return { remove: () => calls.appListeners.delete(listener) };
    },
  },
  AccessibilityInfo: { ...actual.AccessibilityInfo, sendAccessibilityEvent: vi.fn(), announceForAccessibility: vi.fn() },
  Switch: ({ value, onValueChange, disabled, accessibilityLabel }: { value: boolean; onValueChange: (v: boolean) => void; disabled?: boolean; accessibilityLabel?: string }) =>
    createElement('button', { role: 'switch', 'aria-label': accessibilityLabel, 'aria-checked': value, disabled, onClick: () => onValueChange(!value) }),
  // O mock global só achata arrays; o estilo por função do Pressable precisa ser resolvido antes.
  Pressable: (props: { style?: unknown; onLongPress?: () => void; accessibilityState?: { expanded?: boolean } }) => (actual.Pressable as unknown as (p: object) => ReactNode)({
    ...props, onContextMenu: props.onLongPress, 'aria-expanded': props.accessibilityState?.expanded,
    style: typeof props.style === 'function' ? props.style({ pressed: false }) : props.style,
  }),
  Alert: { alert: calls.alert },
  TextInput: (props: { ref?: React.Ref<HTMLTextAreaElement>; value?: string; accessibilityLabel?: string; onChangeText?: (value: string) => void }) => createElement('textarea', {
    ref: props.ref,
    value: props.value,
    'aria-label': props.accessibilityLabel,
    onInput: (event: { currentTarget: { value: string } }) => props.onChangeText?.(event.currentTarget.value),
  }),
  };
});
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
// A folha agora monta a NewConversation, que importa o seletor de anexos.
vi.mock('expo-image-picker', () => ({}));
vi.mock('expo-document-picker', () => ({}));
vi.mock('../../chat/draftAttachments', () => ({ retainDraftAttachment: vi.fn(async (a: unknown) => a), removeDraftAttachment: vi.fn() }));
// A lista real lê as descrições traduzidas ao carregar; aqui basta um botão por comando sugerido.
vi.mock('../../chat/SlashSuggest', () => ({ SlashSuggest: ({ matches, onPick }: { matches: { name: string }[]; onPick: (c: { name: string }) => void }) =>
  createElement('div', { 'data-testid': 'slash-suggest' }, matches.map((c) => createElement('button', { key: c.name, 'aria-label': `/${c.name}`, onClick: () => onPick(c) }, c.name))) }));
vi.mock('../ditado/EstiloPill', () => ({
  DictationStyleMenu: ({ open }: { open: boolean }) => open ? createElement('div', { role: 'dialog', 'aria-label': 'ditado_estilo_titulo' }) : null,
  useDictationStyleLabel: () => 'estilo',
}));
vi.mock('../usage/HomeUsageCard', async (original) => ({ ...await original<object>(), HomeUsageCard: () => createElement('div', { 'data-home-usage': true }) }));
vi.mock('../../ui/AttachSheet', () => ({ AttachSheet: ({ open, onPick, onClose }: { open: boolean; onPick: (attachment: unknown) => void; onClose: () => void }) => open ? createElement('div', null,
  createElement('button', { 'aria-label': 'pick-fixture', onClick: () => { onPick({ uri: 'file:///fixture.png', name: 'fixture.png', mime: 'image/png', kind: 'image' }); onClose(); } }),
  createElement('button', { 'aria-label': 'pick-second', onClick: () => { onPick({ uri: 'file:///second.zip', name: 'second.zip', mime: 'application/zip', kind: 'file' }); onClose(); } }),
) : null }));
vi.mock('../../net/uploadFromDisk', () => ({ sendFromDisk: (uri: string) => ({ fromDisk: uri }), diskFileSize: async () => 4096 }));
vi.mock('../ditado/useDitado', () => ({ useDitado: ({ onFim }: { onFim: (file: File) => void }) => {
  const [gravando, setGravando] = useState(false);
  return { gravando, rms: 0, iniciar: async () => { calls.startDictation(); if (calls.startPending) await calls.startPending; setGravando(true); }, parar: async () => {
    calls.stopDictation(); setGravando(false); onFim(new File(['audio'], 'fixture.wav', { type: 'audio/wav' }));
  } };
} }));
vi.mock('../../ui/AnchoredPanel', () => ({
  AnchoredPanel: ({ open, children, label, onClose, onDismissed }: {
    open: boolean; children: ReactNode; label: string; onClose: () => void; onDismissed?: () => void;
  }) => {
    const [retained, setRetained] = useState(open);
    const callback = useRef(onDismissed);
    callback.current = onDismissed;
    useEffect(() => {
      if (label !== 'native_new_chat_folder') return;
      if (open) setRetained(true);
      else if (retained) calls.dismiss = () => { setRetained(false); calls.dismiss = null; callback.current?.(); };
    }, [open, retained, label]);
    const shown = open || (label === 'native_new_chat_folder' && retained);
    return shown ? createElement('div', { 'data-testid': 'folder-panel', 'aria-label': label,
      'data-folder-panel': label === 'native_new_chat_folder' ? 'true' : undefined, 'data-open': String(open) }, children,
      createElement('button', { onClick: onClose, 'aria-label': 'close-panel' }),
      createElement('button', { onClick: onClose, 'aria-label': 'back-panel' })) : null;
  },
}));
vi.mock('./CwdPicker', async (original) => {
  const { CwdPicker } = await original<typeof import('./CwdPicker')>();
  return { CwdPicker: (props: Parameters<typeof CwdPicker>[0]) => {
    useEffect(() => {
      calls.pickerActive++;
      calls.pickerPeak = Math.max(calls.pickerPeak, calls.pickerActive);
      calls.pickerHistory.push(calls.pickerActive);
      return () => { calls.pickerActive--; calls.pickerHistory.push(calls.pickerActive); };
    }, []);
    return createElement('div', { 'data-testid': 'cwd-picker' }, createElement(CwdPicker, props));
  } };
});
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign(
    // A máquina da conversa sai da pílula de máquina, não do servidor ativo: `target` só entra na lista.
    (selector: (state: { activeId: string; servers: typeof server[] }) => unknown) =>
      selector({ activeId: calls.activeId, servers: calls.target ? [server, calls.target] : [server] }),
    { getState: () => ({ servers: calls.target ? [server, calls.target] : [server], active: () => server }) },
  ),
}));
vi.mock('../../stores/prefs', () => ({ prefs: {
  getString: (key: string) => calls.saved(key) ?? localStorage.getItem(key) ?? undefined,
  getBoolean: (key: string) => calls.saved(key) === undefined ? undefined : calls.saved(key) !== 'false',
  getNumber: (key: string) => calls.saved(key) === undefined ? undefined : 1,
  set: (key: string, value: string) => { calls.save(key, value); localStorage.setItem(key, value); },
  remove: (key: string) => localStorage.removeItem(key),
} }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/HangarMark', () => ({ HangarMark: () => null }));
vi.mock('../../ui/Glass', () => ({ Glass: ({ children }: { children: ReactNode }) => createElement('div', null, children),
  alphaDoVidro: () => 1, useReduceTransparency: () => false }));
vi.mock('@react-native-menu/menu', () => ({
  MenuView: () => { throw new Error('creation-must-use-anchored-panel'); },
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  transcribeDictationForServer: calls.transcribe,
  listClaudeConfigsForServer: calls.configs,
  getRootsForServer: calls.roots, scanDirForServer: calls.scan, fetchSessionsForServer: calls.sessions,
  addRootForServer: calls.addRoot,
  probeServerResponse: vi.fn().mockImplementation(async (_server: unknown, path: string) => path === '/api/cotas/sugestao'
    ? new Response(JSON.stringify(calls.suggestion ?? { detail: 'sem-conta-legivel' }), { status: calls.suggestion ? 200 : 404 })
    : new Response(JSON.stringify(calls.cotas))),
  getEnginesForServer: calls.engines,
  getAgentModels: calls.agentModels,
  // Sonda de providers da folha nova: sem ela o teste fazia fetch de verdade para b.local.
  getProvidersForServer: calls.providers,
  getSessionDefaultsForServer: calls.defaults,
  readSessionDefaultsForServer: async (...args: unknown[]) => ({ defaults: await calls.defaults(...args), accountPermission: calls.agyMode,
    accountPermissionHeadless: calls.agyMode }),
  saveSessionDefaultsForServer: calls.saveDefaults,
  setClaudeDefaultsForServer: calls.claudeDefaults,
  applySessionDefault: calls.applyDefault,
  getConfigForServer: calls.config,
  getMeForServer: calls.me,
  setServiceTier: calls.mutate, setModelEffort: calls.mutate, setCodexModel: calls.mutate,
  setEngineModel: calls.mutate, setPiModel: calls.mutate, setKimiModel: calls.mutate,
  setPermissionMode: calls.mutate,
  modelOptions: vi.fn().mockResolvedValue({ models: [], reduced: false }),
  getSessions: vi.fn().mockResolvedValue([]),
  getCodexAccountsForServer: calls.accounts,
  getAntigravityAccountsForServer: calls.agy,
  modelOptionsForServer: calls.models,
  prepareCodexAccountForServer: calls.prepare,
  getCodexPreparationForServer: calls.preparation,
  createSessionForServer: calls.create,
  prewarmSessionForServer: calls.prewarm,
  releasePrewarmForServer: calls.releasePrewarm,
  getWorktreesForServer: calls.worktrees,
  getFolderBranchesForServer: calls.branches,
  getNewChatCommandsForServer: calls.commands,
  sendInputForServer: calls.send,
  uploadFromDiskForServer: calls.upload,
  getHistory: calls.history,
  getArchivePorCwd: calls.archives,
  resumeArchivedConversation: calls.resume,
  placementSuggestionFor: calls.placement,
  placementRuleOfferFor: calls.ruleOffer,
}));
vi.mock('@hangar/core/src/paraglide/messages', async (importOriginal) => ({ ...await importOriginal<object>(), codex_ui_account: () => 'codex_ui_account', codex_ui_login_error: () => 'codex_ui_login_error',
  codex_ui_prepare_error: () => 'codex_ui_prepare_error', codex_ui_unknown: () => 'codex_ui_unknown',
  codex_ui_abrindo_sessao: () => 'codex_ui_abrindo_sessao',
  criar_subagente: () => 'criar_subagente', criar_subagente_padrao: () => 'criar_subagente_padrao',
  criar_subagente_ajuda: () => 'criar_subagente_ajuda',
  composer_esforco: () => 'composer_esforco', composer_modelo: () => 'composer_modelo',
  comum_carregando: () => 'comum_carregando', comum_conta_claude: () => 'comum_conta_claude',
  comum_motor: () => 'comum_motor', comum_nome: () => 'comum_nome', comum_provider: () => 'comum_provider', nova_conversa_opcoes_fechar: () => 'nova_conversa_opcoes_fechar',
  contas_nao_conectada: () => 'contas_nao_conectada', cota_conta_parada: () => 'cota_conta_parada',
  cota_precisa_entrar: () => 'cota_precisa_entrar', cota_sem_cota: () => 'cota_sem_cota',
  criar_abre_padrao: ({ erro }: { erro: string }) => `criar_abre_padrao:${erro}`, criar_avancado: () => 'criar_avancado',
  native_create_default_failed: ({ erro }: { erro: string }) => `default_failed:${erro}`,
  criar_caminho_placeholder: () => 'criar_caminho_placeholder', criar_claude_sua_conta: () => 'criar_claude_sua_conta',
  criar_conta_aria: () => 'criar_conta_aria', criar_criando: () => 'criar_criando', criar_ja_existe: () => 'criar_ja_existe',
  criar_lista_reduzida: () => 'criar_lista_reduzida', criar_modelos_erro: () => 'criar_modelos_erro',
  criar_nome_placeholder: () => 'criar_nome_placeholder', criar_outra_pasta: () => 'criar_outra_pasta',
  criar_padrao: () => 'criar_padrao', criar_padrao_modo: ({ modo }: { modo: string }) => `criar_padrao_modo:${modo}`, criar_permissao: () => 'criar_permissao', criar_permissao_padrao: () => 'criar_permissao_padrao',
  criar_raciocinio: () => 'criar_raciocinio', criar_retomar: () => 'criar_retomar', criar_retomar_acao: () => 'criar_retomar_acao',
  criar_retomar_escolha: () => 'criar_retomar_escolha', criar_sessao_erro: () => 'criar_sessao_erro', criar_usar: () => 'criar_usar',
  criar_verificando: () => 'criar_verificando', criar_sessao: () => 'criar_sessao', sessao_nova: () => 'sessao_nova',
  switcher_atual: () => 'switcher_atual',
  criar_projeto_indisponivel: () => 'projeto_indisponivel', criar_projeto_salvar_erro: () => 'projeto_salvar_erro',
  criar_motores_erro: () => 'motores_erro', servidor_nao_existe: () => 'servidor_nao_existe',
  arquivo_carregando: () => 'carregando', arquivo_carregar_raizes_erro: () => 'raizes_erro',
  arquivo_sem_raizes: () => 'sem_raizes', arquivo_buscar_pasta: () => 'buscar_pasta',
  arquivo_sem_subpastas: () => 'sem_subpastas', arquivo_sem_resultados: () => 'sem_resultados',
  arquivo_usar_pasta: () => 'usar_pasta', arquivo_abrir: ({ nome }: { nome: string }) => `abrir:${nome}`,
  arquivo_ler_falhou: () => 'ler_falhou', arquivo_pasta_nao_encontrada: () => 'pasta_nao_encontrada',
  arquivo_sem_permissao: () => 'sem_permissao', arquivo_ilegivel: () => 'ilegivel',
  arquivo_raiz_nao_liberada: () => 'raiz_nao_liberada', arquivo_caminho_invalido: () => 'caminho_invalido',
  native_create_provider_missing: ({ p }: { p: string }) => `native_create_provider_missing:${p}`,
  native_create_provider_execution_denied: ({ p }: { p: string }) => `native_create_provider_execution_denied:${p}`,
  native_create_roots: () => 'native_create_roots', native_create_roots_failed: () => 'native_create_roots_failed',
  native_create_search: () => 'native_create_search', native_create_path: () => 'native_create_path',
  native_create_use_folder: () => 'native_create_use_folder', native_create_computer_folder: () => 'native_create_computer_folder',
  native_create_no_subfolders: () => 'native_create_no_subfolders', native_create_no_results: () => 'native_create_no_results',
  native_create_open: ({ nome }: { nome: string }) => `native_create_open:${nome}`, native_create_use: () => 'native_create_use',
  native_new_chat_recent_aria: ({ path }: { path: string }) => `native_new_chat_recent_aria:${path}`,
  native_create_path_placeholder: () => 'native_create_path_placeholder', native_create_path_aria: () => 'native_create_path_aria',
  native_retry: () => 'native_retry', cota_conta_no_limite: ({ janela }: { janela: string }) => `cota_conta_no_limite:${janela}`,
  new_chat_account_switched: ({ conta }: { conta: string }) => `new_chat_account_switched:${conta}`,
  new_chat_account_force_note: ({ conta, pct, janela, destino }: Record<string, string>) => `force_note:${conta}:${pct}:${janela}:${destino}`,
  new_chat_account_force_action: ({ conta }: { conta: string }) => `force_action:${conta}`,
  new_chat_account_forced_note: ({ conta, pct, janela }: Record<string, string>) => `forced_note:${conta}:${pct}:${janela}`,
  comum_desfazer: () => 'comum_desfazer',
  cota_janela_7d: () => 'na_semana', cota_janela_5h: () => 'nas_5h', cota_janela_outra: ({ janela }: { janela: string }) => `na_janela:${janela}`,
  native_dictation_active: () => 'native_dictation_active', native_dictation_level: () => 'native_dictation_level',
  native_dictation_cancel: () => 'native_dictation_cancel',
  nova_conversa_placeholder: () => 'nova_conversa_placeholder', nova_conversa_enviar: () => 'nova_conversa_enviar',
  native_new_chat_folder: () => 'native_new_chat_folder', native_empty_chat_hint: () => 'native_empty_chat_hint',
  native_new_chat_no_project: () => 'native_new_chat_no_project', native_new_chat_no_project_hint: () => 'native_new_chat_no_project_hint',
  nova_conversa_opcoes: () => 'nova_conversa_opcoes', nova_conversa_sem_destino: () => 'nova_conversa_sem_destino',
  nova_conversa_destino_hint: () => 'nova_conversa_destino_hint', nova_conversa_config_hint: () => 'nova_conversa_config_hint',
  nova_conversa_guardada: () => 'nova_conversa_guardada', nova_conversa_abrir: () => 'nova_conversa_abrir',
  nova_conversa_reenviar: () => 'nova_conversa_reenviar', nova_conversa_conferir: () => 'nova_conversa_conferir',
  new_conversation_received_messages: () => 'new_conversation_received_messages',
  new_conversation_no_received_messages: () => 'new_conversation_no_received_messages',
  nova_conversa_adotar: () => 'nova_conversa_adotar', nova_conversa_descartar: () => 'nova_conversa_descartar',
  nova_conversa_nome_automatico: () => 'nova_conversa_nome_automatico',
  nova_conversa_retomada_selecionada: () => 'nova_conversa_retomada_selecionada',
  nova_conversa_criacao_incerta: () => 'nova_conversa_criacao_incerta', nova_conversa_envio_incerto: () => 'nova_conversa_envio_incerto',
  criar_sessao_recuperacao_nao_vazia: () => 'criar_sessao_recuperacao_nao_vazia',
  nova_conversa_salvar_erro: () => 'nova_conversa_salvar_erro', nova_conversa_servidor_ausente: () => 'nova_conversa_servidor_ausente',
  nova_conversa_resultado_salvar_erro: () => 'nova_conversa_resultado_salvar_erro',
  nova_conversa_envio_recusado: ({ erro }: { erro: string }) => `nova_conversa_envio_recusado:${erro}`,
  nova_conversa_envio_conferir_erro: ({ erro }: { erro: string }) => `nova_conversa_envio_conferir_erro:${erro}`,
  // Chaves das peças do redesign (caixa de envio, anexo, ditado, uso, menu do chip): devolvem o próprio nome.
  ...Object.fromEntries((
    'board_arquivo board_falha_upload board_imagem board_remover_anexo chat_envio_incerto chat_historico_sem_resposta chat_nao_carregou_historico ' +
    'chat_servidor_removido composer_adicionar_ao_chat composer_adicionar_arquivos composer_anexar_arquivo composer_camera composer_ditado_indisponivel ' +
    'composer_ditado_interrompido composer_falha_gravacao composer_falha_transcricao composer_fotos composer_gravar_audio composer_mensagem_para ' +
    'composer_mic_style_hint composer_parar_gravacao composer_sem_acesso_camera composer_sem_acesso_fotos composer_sem_acesso_mic ' +
    'composer_submission_recover_first composer_transcrevendo_audio composer_transcrever_de_novo composer_transcricao_vazia criar_mais_opcoes ' +
    'criar_modo_exec criar_modo_exec_headless criar_modo_exec_headless_resumo criar_modo_exec_headless_resumo_codex criar_modo_exec_tmux ' +
    'criar_modo_exec_tmux_resumo criar_modo_exec_tmux_resumo_codex ctx_anexos_da_sessao ditado_estilo_titulo draft_clear_error draft_invalid ' +
    'draft_read_error draft_write_error home_usage_30d home_usage_7d home_usage_active_days home_usage_activity home_usage_show_activity home_usage_hide_activity home_usage_all home_usage_cost ' +
    'home_usage_day home_usage_empty home_usage_load_failed home_usage_method home_usage_model_count home_usage_models home_usage_overview ' +
    'home_usage_partial home_usage_partial_short home_usage_period_unsupported home_usage_sessions home_usage_today home_usage_tokens home_usage_top_model home_usage_warming ' +
    'home_usage_warming_timeout native_close native_create_checkout_branch native_create_checkout_current native_create_checkout_failed ' +
    'native_create_checkout_loading native_create_checkout_worktree ' +
    'native_create_codex_account native_loading native_new_chat_machine native_network_error criar_providers_erro ' +
    'native_new_chat_no_accounts nova_conversa_anexo_falhou nova_conversa_candidata nova_conversa_conferir_erro nova_conversa_criando ' +
    'nova_conversa_nao_encontrada nova_conversa_nome_conflito nova_conversa_so_terminal nova_conversa_tentativa_invalida sync_retry ' +
    'worktree_menu_pill_nova worktree_menu_pill_existente worktree_menu_nome_sessao ' +
    'worktree_menu_titulo worktree_menu_pasta worktree_menu_pasta_dica worktree_menu_nova worktree_menu_nova_dica worktree_menu_existente ' +
    'worktree_menu_existentes worktree_menu_uma worktree_menu_n worktree_menu_n_em_uso worktree_menu_nenhuma worktree_menu_em_uso ' +
    'worktree_menu_buscar worktree_menu_no_match native_create_checkout_dirty native_folder_git_branch_entry ' +
    'worktree_menu_ocupada worktree_menu_parte_de worktree_menu_branch worktree_menu_ja_existe worktree_menu_ja_aberta worktree_menu_pasta_destino ' +
    'worktree_nova_so_remoto worktree_subagentes worktree_parada_dias worktree_dias_atras ' +
    'native_new_chat_recents native_new_chat_hero native_new_chat_hero_in native_new_chat_no_project_line native_new_chat_choose_folder native_new_chat_start_without_project native_new_chat_on_machine ' +
    'native_new_chat_place_new native_new_chat_place_here ' +
    'native_new_chat_machine_menu_title native_new_chat_machine_demo native_new_chat_machine_demo_hint native_new_chat_machine_offline native_new_chat_machine_more ' +
    'native_new_chat_machine_suggested native_placement_rule_offer native_placement_rule_open ' +
    'native_create_copies_1 native_create_copies native_create_use_named native_where_new native_where_existing ' +
    'composer_session_settings composer_session_settings_hint native_ctl_model_title native_ctl_no_results ' +
    'model_picker_search native_picker_favorites native_picker_favorite native_picker_unfavorite native_picker_no_favorites native_picker_no_reasoning ' +
    'comum_nenhum_modelo native_new_chat_reasoning native_ctl_loading native_ctl_retry native_ctl_failed ' +
    'native_ctl_fast native_ctl_fast_on native_ctl_fast_off native_ctl_fast_hint native_ctl_fast_unavailable ' +
    'native_ctl_speed native_ctl_speed_normal native_ctl_speed_ultrafast native_ctl_speed_normal_hint native_ctl_speed_fast_hint ' +
    'native_ctl_speed_ultrafast_hint native_ctl_speed_ultrafast_unavailable cliproxy_bound_account cliproxy_no_bound_account ' +
    'cliproxy_choose_connected_account conta_cota_sem_leitura ' +
    'reasoning_level_none reasoning_level_minimal reasoning_level_low reasoning_level_medium reasoning_level_high reasoning_level_xhigh reasoning_level_max reasoning_level_ultra ' +
    'native_kimi_mode_manual native_kimi_mode_yolo native_kimi_mode_auto native_mode_plan native_mode_manual native_mode_auto native_mode_acceptEdits native_mode_bypassPermissions native_mode_dontAsk chat_mode_plan config_motores_modelo_padrao ' +
    'codex_contexto_titulo codex_contexto_padrao codex_contexto_salvando comum_falha_aplicar config_server_tentar_de_novo home_new_conversation ' +
    'tags_apply_all tags_apply_ok tags_apply_offline tags_apply_old tags_apply_absent tags_apply_failed tags_apply_retry tags_saving tags_apply_needs_default ' +
    'native_create_provider_aria native_create_default_for_harness native_claude_provider_picker native_voice_models_refresh ' +
    'mobile_picker_use_default mobile_picker_default_saved mobile_picker_model_missing mobile_reasoning_extra permission_account_default subagent_section ' +
    'criar_criar criar_agente comum_voltar comum_cancelar criar_escolher_pasta native_create_worktrees native_create_worktrees_merged native_create_worktree_session ' +
    'mobile_create_antigravity_account mobile_antigravity_default_account mobile_antigravity_signed_in mobile_antigravity_login_unknown ' +
    'mobile_antigravity_accounts_error mobile_antigravity_sign_in_first mobile_antigravity_signed_out mobile_antigravity_terms_create_hint erro_agy_ausente ' +
    'mobile_antigravity_extra_headless_only'
  ).split(' ').map((k) => [k, () => k])) }));

import { motivoCotaAntiga, type CotaContaResumo } from '@hangar/core';
import { CreateSessionSheet } from './CreateSessionSheet';
import { _resetNewConversationForTests } from '../../stores/newConversation';
import { _resetCarriedForTests } from './NewConversation';
import { retainDraftAttachment } from '../../chat/draftAttachments';
import { useAgentModelsStore } from '../../stores/agentModels';
import { useSessions } from '../../stores/sessions';
import { announceAntigravitySignedIn } from '../accounts/antigravitySignal';

const connected = { id: 'work', credential_id: 'codex:/work', name: 'Trabalho', home: '/work', is_default: false, auth: { method: 'oauth', status: 'connected', email: 'work@example.com', plan: 'Plus' }, sync: { status: 'ready', trust_pending: false, issues: [] } };
const defaultAccount = { id: 'default', credential_id: 'codex:/default', name: 'Padrão', home: '/default', is_default: true, auth: { method: 'oauth', status: 'connected', email: 'default@example.com', plan: 'Plus' }, sync: { status: 'ready', trust_pending: false, issues: [] } };
const archived = { project: '-repo', cwd: '/repo', session_id: 'sid-1', mtime: 1, preview: 'continuação', ultima: 'última mensagem', live: false, config_dir: null, conta: 'Trabalho', provider: 'codex', codex_account: 'work', codex_home: '/work' };

const nativeCanceled = () => new Error('fetch failed: FetchRequestCanceledException: Fetch request has been canceled (at Expo/NativeResponse.swift:63)');

async function appState(state: string) {
  await act(async () => {
    calls.appState = state;
    for (const listener of calls.appListeners) listener(state);
  });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

// Teste que falha antes do próprio unmount deixaria a tela viva durante os seguintes.
const mountedRoots = new Set<Root>();
function createRoot(container: Element): Root {
  const root = createReactRoot(container);
  const unmount = root.unmount.bind(root);
  root.unmount = () => { mountedRoots.delete(root); unmount(); };
  mountedRoots.add(root);
  return root;
}

describe('CreateSessionSheet Codex', () => {
  afterEach(async () => {
    const failures: unknown[] = [];
    for (const root of [...mountedRoots]) {
      try { await act(async () => root.unmount()); } catch (error) { failures.push(error); }
    }
    mountedRoots.clear();
    vi.useRealTimers();
    vi.restoreAllMocks();
    if (failures.length) throw new AggregateError(failures, 'unmount_failed');
  });
  beforeEach(() => {
    calls.contextFetch.mockReset().mockImplementation(async () => new Response(JSON.stringify({ contexto_estendido: true })));
    vi.spyOn(globalThis, 'fetch').mockImplementation((input, init) => calls.contextFetch(input, init));
    calls.dismiss = null;
    calls.appState = 'active';
    calls.appListeners.clear();
    calls.agyMode = null;
    calls.focused = true;
    calls.pickerActive = 0;
    calls.pickerPeak = 0;
    calls.pickerHistory = [];
    calls.target = null;
    calls.activeId = server.id;
    calls.startPending = null;
    calls.cotas = [];
    calls.suggestion = null;
    calls.save.mockReset();
    calls.startDictation.mockReset();
    calls.stopDictation.mockReset();
    calls.transcribe.mockReset().mockResolvedValue({ text: 'spoken-fixture' });
    calls.roots.mockReset().mockResolvedValue([{ name: 'Repo', path: '/repo' }]);
    calls.addRoot.mockReset();
    calls.scan.mockReset().mockResolvedValue({ entries: [] });
    calls.sessions.mockReset().mockResolvedValue([]);
    calls.configs.mockReset().mockResolvedValue([]);
    calls.engines.mockReset().mockResolvedValue({ motores: {} });
    calls.accounts.mockReset().mockResolvedValue([connected]);
    calls.agy.mockReset().mockResolvedValue({ instalado: true, contas: [] });
    // Sem sugestão por padrão: a pílula fica na máquina de sempre.
    calls.placement.mockReset().mockResolvedValue(null);
    calls.ruleOffer.mockReset().mockResolvedValue(null);
    calls.mutate.mockReset();
    calls.providers.mockReset().mockResolvedValue({});
    calls.defaults.mockReset().mockResolvedValue(null);
    calls.saveDefaults.mockReset().mockImplementation(async (_server, _provider, value) => value);
    calls.claudeDefaults.mockReset().mockResolvedValue({ ok: true, written: [] });
    calls.applyDefault.mockReset().mockResolvedValue(undefined);
    calls.config.mockReset().mockResolvedValue({ campos: { headless_default: { valor: true, definido: true, origem: 'app' } }, somente_leitura: {} });
    calls.me.mockReset().mockResolvedValue({ role: 'owner', name: null });
    calls.models.mockReset().mockResolvedValue({ models: [], reduced: false });
    calls.agentModels.mockReset().mockResolvedValue(null);
    useAgentModelsStore.setState({ byServer: {} });
    calls.prepare.mockReset().mockResolvedValue({ status: 'ready', trust_pending: false, issues: [] });
    calls.preparation.mockReset();
    calls.create.mockReset().mockResolvedValue({ name: 'nova', state: 'idle' });
    // Sem resposta por padrão: os testes que não tratam da reserva criam pelo caminho frio.
    calls.prewarm.mockReset().mockImplementation(() => new Promise(() => {}));
    calls.releasePrewarm.mockReset().mockResolvedValue(undefined);
    calls.worktrees.mockReset().mockResolvedValue([]);
    calls.branches.mockReset().mockResolvedValue({ current: 'main', branches: ['main'], remotes: [], dirty: false });
    calls.commands.mockReset().mockResolvedValue([]);
    calls.send.mockReset().mockResolvedValue(undefined);
    calls.upload.mockReset().mockImplementation(async (_server: unknown, _session: string, meta: { name: string }) => ({ path: `/up/${meta.name}` }));
    calls.history.mockReset().mockResolvedValue([]);
    calls.archives.mockReset().mockResolvedValue([]);
    calls.resume.mockReset().mockResolvedValue({ name: 'retomada', state: 'idle' });
    calls.replace.mockReset();
    calls.alert.mockReset();
    localStorage.clear();
    _resetNewConversationForTests();
    // O texto digitado sobrevive à remontagem da tela; entre testes ele não pode vazar.
    _resetCarriedForTests();
  });

  const button = (container: HTMLElement, text: string) => {
    const buttons = [...container.querySelectorAll('button')];
    return buttons.find((b) => b.getAttribute('aria-label') === text) ?? buttons.find((b) => b.textContent === text);
  };
  // O menu compacto diz o nome da pasta no botão ("Usar api"); o formulário cheio, "Usar esta pasta".
  const useFolderButton = (container: HTMLElement) => button(container, 'native_create_use_named') ?? button(container, 'native_create_use_folder');
  // Escolha de velocidade do painel: Normal, Fast e Ultra Fast.
  const speedRadio = (container: HTMLElement, label: string) => container.querySelector<HTMLButtonElement>(`[role="radio"][aria-label="${label}"]`);

  // A barra anda uma parada por vez, como o leitor de tela a move.
  const reasoning = (container: HTMLElement) => container.querySelector<HTMLElement>('[role="adjustable"][aria-label="native_new_chat_reasoning"]');
  async function setReasoning(container: HTMLElement, label: string) {
    for (const key of ['ArrowRight', 'ArrowLeft']) {
      for (let i = 0; i < 8 && reasoning(container)!.getAttribute('aria-valuetext') !== label; i++) {
        await act(async () => reasoning(container)!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true })));
      }
    }
    expect(reasoning(container)!.getAttribute('aria-valuetext')).toBe(label);
  }

  function type(container: HTMLElement, text: string) {
    const input = container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement;
    input.value = text;
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }

  async function send(container: HTMLElement, text = 'oi') {
    for (const panel of container.querySelectorAll<HTMLElement>('[data-testid="folder-panel"][data-open="true"]')) {
      await act(async () => button(panel, 'close-panel')!.click());
    }
    if (picker(container)) await closePanel(container, 'composer_session_settings');
    if (calls.dismiss) await flushDismiss();
    await act(async () => type(container, text));
    await act(async () => button(container, 'nova_conversa_enviar')!.click());
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
  }

  const picker = (container: HTMLElement) => container.querySelector<HTMLElement>('[testid="model-picker"]');

  // A primeira página do seletor; "Mais opções" é a segunda, com o voltar.
  async function openSettings(container: HTMLElement) {
    if (!picker(container)) await act(async () => button(container, 'composer_session_settings')!.click());
    const back = button(picker(container)!, 'comum_voltar');
    if (back) await act(async () => back.click());
  }

  async function closePanel(container: HTMLElement, label?: string) {
    if (label === 'composer_session_settings') {
      await act(async () => button(picker(container)!, 'native_close')!.click());
      return;
    }
    const panel = label ? container.querySelector(`[data-testid="folder-panel"][aria-label="${label}"]`) : container;
    await act(async () => button(panel as HTMLElement, 'close-panel')!.click());
  }

  async function openOptions(container: HTMLElement) {
    if (!picker(container)) await openSettings(container);
    const more = button(picker(container)!, 'criar_mais_opcoes');
    if (more) await act(async () => more.click());
  }

  async function openFolder(container: HTMLElement) {
    const trigger = [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith('native_new_chat_folder:'))!;
    await act(async () => trigger.click());
  }

  async function pickAccount(container: HTMLElement, value: string, codex = true) {
    const label = codex ? 'native_create_codex_account' : 'comum_conta_claude';
    const trigger = [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith(`${label}:`))!;
    await act(async () => trigger.click());
    await act(async () => button(container, value)!.click());
  }

  // Gravações em cadeia (padrão, espelho, outras máquinas) resolvem em várias voltas.
  async function settle() {
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
  }

  async function flushDismiss() {
    expect(calls.dismiss).toBeTruthy();
    await act(async () => calls.dismiss!());
  }

  async function renderSheet(strict = false, chooseCodex = true) {
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(strict ? createElement(StrictMode, null, createElement(CreateSessionSheet)) : createElement(CreateSessionSheet)));
    await act(async () => Promise.resolve());
    if (chooseCodex) {
      await openSettings(container);
      await act(async () => button(container, 'Codex')!.click());
      await closePanel(container, 'composer_session_settings');
    }
    await act(async () => Promise.resolve());
    return { container, root };
  }

  it('no aceite de par o pedido sai sem pasta e sem reserva; a pasta escolhida entra e o × a tira', async () => {
    const bodies: unknown[] = [];
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet, { layout: 'pair', initial: { server: server.id }, onPairBody: (body: unknown) => bodies.push(body) })));
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
    try {
      const last = () => bodies[bodies.length - 1] as Record<string, unknown> | null;
      expect(last()).toMatchObject({ provider: 'claude', remember_provider: true });
      expect(last()).not.toHaveProperty('cwd');
      expect(last()).not.toHaveProperty('name');
      const field = [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith('native_new_chat_folder:'))!;
      await act(async () => field.click());
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
      await act(async () => button(container, 'native_create_use_named')!.click());
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
      expect(last()).toMatchObject({ provider: 'claude', cwd: '/repo' });
      // A máquina é a da caixa: nem a regra de projeto nem a reserva pré-aquecida entram.
      expect(calls.ruleOffer).not.toHaveBeenCalled();
      expect(calls.prewarm).not.toHaveBeenCalled();
      expect(calls.placement).not.toHaveBeenCalled();
      const clear = [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => ['Tirar a pasta', 'Clear folder'].includes(b.getAttribute('aria-label') ?? ''))!;
      await act(async () => clear.click());
      for (let i = 0; i < 2; i++) await act(async () => Promise.resolve());
      expect(last()).not.toHaveProperty('cwd');
    } finally { await act(async () => root.unmount()); }
  });

  async function renderPair(pairName: string) {
    const bodies: unknown[] = [];
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet, { layout: 'pair', initial: { server: server.id }, pairName, onPairBody: (body: unknown) => bodies.push(body) })));
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
    const last = () => bodies[bodies.length - 1] as Record<string, unknown> | null;
    const pickRepo = async () => {
      await openFolder(container);
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
      await act(async () => button(container, 'native_create_use_named')!.click());
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
    };
    const newWorktree = async () => {
      const pill = [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith('native_create_checkout_branch'))!;
      await act(async () => pill.click());
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
      const panel = container.querySelector('[data-testid="folder-panel"][aria-label="native_create_checkout_branch"]') as HTMLElement;
      await act(async () => button(panel, 'native_where_new')!.click());
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
    };
    return { container, root, last, pickRepo, newWorktree };
  }

  it('no aceite de par a worktree nova sem branch digitada leva o nome do aceite, e é ele que o seletor confere', async () => {
    const { root, last, pickRepo, newWorktree } = await renderPair('Revisão API');
    try {
      await pickRepo();
      await newWorktree();
      expect(last()).toMatchObject({ cwd: '/repo', new_branch: true, branch: 'Revisao-API' });
    } finally { await act(async () => root.unmount()); }
  });

  it('no aceite de par o nome que vira uma branch já aberta trava o pedido, como no Criar', async () => {
    const { root, last, pickRepo, newWorktree } = await renderPair('main');
    try {
      await pickRepo();
      await newWorktree();
      expect(last()).toBeNull();
    } finally { await act(async () => root.unmount()); }
  });

  it('no aceite de par as opções não têm Nome, a recente não vira pasta lembrada e a cota antiga não aparece', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }]);
    const antiga: CotaContaResumo = { id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '5h', pct: 42 }], motivo: 'sem-resposta' };
    calls.cotas = [antiga];
    const session = (name: string, cwd: string, last_activity: number) => ({ name, cwd, last_activity, state: 'idle' });
    useSessions.setState({ byServerRecord: { [server.id]: [session('a', '/repo/web', 40), session('b', '/repo/api', 30)] } } as never);
    localStorage.removeItem(`create.project.v1:${server.id}`);
    const { container, root } = await renderPair('revisao');
    try {
      await act(async () => button(container, 'native_new_chat_recent_aria:/repo/api')!.click());
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(localStorage.getItem(`create.project.v1:${server.id}`)).toBeNull();
      await openOptions(container);
      expect(container.querySelector('textarea[aria-label="comum_nome"]')).toBeNull();
      expect(container.textContent).not.toContain(motivoCotaAntiga(antiga));
    } finally {
      useSessions.setState({ byServerRecord: {} } as never);
      await act(async () => root.unmount());
    }
  });

  it('no aceite de par sem a máquina da caixa na lista o motivo aparece no lugar das escolhas', async () => {
    const bodies: unknown[] = [];
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet, { layout: 'pair', initial: { server: 'fora-da-lista' }, onPairBody: (body: unknown) => bodies.push(body) })));
    for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
    try {
      expect(container.querySelector('[role="alert"]')?.textContent).toBeTruthy();
      expect(bodies).toEqual([]);
    } finally { await act(async () => root.unmount()); }
  });

  it('a pílula vem na máquina sugerida pelo balanceamento, com o motivo no menu, sem virar escolha lembrada', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    calls.placement.mockResolvedValue({ serverId: 'server-c', text: 'motivo-fixture' });
    const { container, root } = await renderSheet(false, false);
    try {
      expect(calls.placement).toHaveBeenCalledTimes(1);
      expect(calls.placement.mock.calls[0]?.[0]).toMatchObject({ id: 'server-b' });
      expect(button(container, 'native_new_chat_machine: Servidor C')).toBeTruthy();
      await act(async () => button(container, 'native_new_chat_machine: Servidor C')!.click());
      expect(container.textContent).toContain('native_new_chat_machine_suggested');
      expect(calls.save).not.toHaveBeenCalledWith('create.machine.v1', 'server-c');
    } finally { await act(async () => root.unmount()); }
  });

  it('máquina trocada à mão antes de a sugestão chegar continua a escolhida', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    const pending = deferred<{ serverId: string; text: string } | null>();
    calls.placement.mockReturnValue(pending.promise);
    const { container, root } = await renderSheet(false, false);
    try {
      await act(async () => button(container, 'native_new_chat_machine: Servidor B')!.click());
      await act(async () => button(container, 'Servidor C')!.click());
      await act(async () => pending.resolve({ serverId: 'server-b', text: 'motivo-fixture' }));
      expect(button(container, 'native_new_chat_machine: Servidor C')).toBeTruthy();
      expect(calls.placement).toHaveBeenCalledTimes(1);
    } finally { await act(async () => root.unmount()); }
  });

  it('sugestão que chega depois de a pessoa mexer na tela só mostra o motivo, sem trocar a máquina', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    const pending = deferred<{ serverId: string; text: string } | null>();
    calls.placement.mockReturnValue(pending.promise);
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'Codex')!.click());
      await closePanel(container, 'composer_session_settings');
      await act(async () => pending.resolve({ serverId: 'server-c', text: 'motivo-fixture' }));
      expect(button(container, 'native_new_chat_machine: Servidor B')).toBeTruthy();
      await act(async () => button(container, 'native_new_chat_machine: Servidor B')!.click());
      expect(container.textContent).toContain('native_new_chat_machine_suggested');
    } finally { await act(async () => root.unmount()); }
  });

  it('aberta pelo assistente com um motor, só cria depois de o motor chegar', async () => {
    let deliver: (value: { motores: Record<string, { label: string; model: string }> }) => void = () => {};
    calls.engines.mockReturnValue(new Promise((resolve) => { deliver = resolve; }));
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet, { initial: { engine: 'proxy' } })));
    await act(async () => Promise.resolve());
    try {
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
      await act(async () => deliver({ motores: { proxy: { label: 'Proxy', model: 'sol' } } }));
      await send(container);
      expect(calls.create.mock.calls[0]?.[1]).toEqual(expect.objectContaining({ engine: 'proxy' }));
    } finally {
      root.unmount();
    }
  });

  it('motor pedido ausente na primeira leitura segue segurando a criação quando a máquina é renovada', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    calls.engines.mockResolvedValueOnce({ motores: {} }).mockResolvedValue({ motores: { proxy: { label: 'Proxy', model: 'sol' } } });
    const container = document.createElement('div');
    const root = createRoot(container);
    const sheet = () => createElement(CreateSessionSheet, { initial: { server: 'server-c', engine: 'proxy' } });
    await act(async () => root.render(sheet()));
    await act(async () => Promise.resolve());
    try {
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
      // Mesma máquina com o token renovado: o formulário não remonta, só relê os motores.
      calls.target = { ...calls.target, token: 'token-c2' };
      await act(async () => root.render(sheet()));
      await act(async () => Promise.resolve());
      expect(calls.engines).toHaveBeenCalledTimes(2);
      await send(container);
      expect(calls.create.mock.calls[0]?.[1]).toEqual(expect.objectContaining({ engine: 'proxy' }));
    } finally {
      await act(async () => root.unmount());
    }
  });

  it('motor pedido já resolvido continua escolhido quando a máquina é renovada', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    calls.engines.mockResolvedValue({ motores: { proxy: { label: 'Proxy', model: 'sol' } } });
    const container = document.createElement('div');
    const root = createRoot(container);
    const sheet = () => createElement(CreateSessionSheet, { initial: { server: 'server-c', engine: 'proxy' } });
    await act(async () => root.render(sheet()));
    await act(async () => Promise.resolve());
    try {
      calls.target = { ...calls.target, token: 'token-c2' };
      await act(async () => root.render(sheet()));
      await act(async () => Promise.resolve());
      await send(container);
      expect(calls.create.mock.calls[0]?.[1]).toEqual(expect.objectContaining({ engine: 'proxy' }));
    } finally {
      await act(async () => root.unmount());
    }
  });

  it('o `/` sem sessão sugere a lista da conta e pasta escolhidas, e a escolha só entra no campo', async () => {
    calls.commands.mockResolvedValue([
      { name: 'global-skill', display: '/global-skill', description: null, argumentHint: null, source: 'skill', destructive: false },
      { name: 'help', display: '/help', description: null, argumentHint: null, source: 'builtin', destructive: false },
    ]);
    const { container, root } = await renderSheet(false, false);
    try {
      expect(calls.commands).not.toHaveBeenCalled();
      await act(async () => type(container, '/glo'));
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
      expect(calls.commands).toHaveBeenCalledWith(expect.objectContaining({ id: server.id }), expect.anything(), null, expect.any(Boolean));
      const suggest = container.querySelector('[data-testid="slash-suggest"]') as HTMLElement;
      expect([...suggest.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['global-skill']);
      await act(async () => button(suggest, '/global-skill')!.click());
      const field = container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement;
      expect(field.value).toBe('/global-skill ');
      expect(calls.create).not.toHaveBeenCalled();
      expect(calls.send).not.toHaveBeenCalled();
    } finally { act(() => root.unmount()); }
  });

  it('APK usa modelo, esforço e Bypass salvos no servidor pelo desktop', async () => {
    calls.configs.mockResolvedValue([{ path: '/account', label: 'Conta', active: true }]);
    calls.models.mockResolvedValue({ models: [{ id: 'opus', name: 'Opus' }], reduced: false });
    calls.defaults.mockResolvedValue({ model: 'opus', effort: 'high', permission: 'bypassPermissions' });
    const { container, root } = await renderSheet(false, false);
    try {
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({
        model: 'opus', effort: 'high', permission_mode: 'bypassPermissions',
      }));
    } finally { act(() => root.unmount()); }
  });

  it('worktree nova com a branch atual da pasta não envia a primeira mensagem', async () => {
    const { container, root } = await renderSheet(false, false);
    try {
      // Na conversa nova o seletor de worktree abre pela pílula de onde o agente trabalha, acima da caixa.
      const pill = [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label')?.startsWith('native_create_checkout_branch'))!;
      await act(async () => pill.click());
      for (let i = 0; i < 3; i++) await act(async () => Promise.resolve());
      const panel = container.querySelector('[data-testid="folder-panel"][aria-label="native_create_checkout_branch"]') as HTMLElement;
      await act(async () => button(panel, 'native_where_new')!.click());
      const field = panel.querySelector('textarea[aria-label="worktree_menu_branch"]') as HTMLTextAreaElement;
      await act(async () => { field.value = 'main'; field.dispatchEvent(new Event('input', { bubbles: true })); });
      expect(panel.textContent).toContain('worktree_menu_ja_aberta');
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
    } finally { act(() => root.unmount()); }
  });

  it('padrão do servidor vence a última escolha local, mas permite trocar nesta abertura', async () => {
    localStorage.setItem('create.choices.v1:server-b', JSON.stringify({ provider: 'claude', model: 'sonnet', effort: 'low' }));
    calls.models.mockResolvedValue({ models: [{ id: 'opus', name: 'Opus' }, { id: 'sonnet', name: 'Sonnet' }], reduced: false });
    calls.defaults.mockResolvedValue({ model: 'opus', effort: 'high', permission: 'bypassPermissions' });
    const { container, root } = await renderSheet(false, false);
    try {
      expect(button(container, 'composer_session_settings')?.getAttribute('aria-valuetext')).toContain('Opus');
      await openSettings(container);
      expect(button(container, 'criar_permissao')!.getAttribute('aria-valuetext')).toBe('native_mode_bypassPermissions');
      await act(async () => button(container, 'criar_permissao')!.click());
      await act(async () => button(container, 'native_mode_manual')!.click());
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ model: 'opus', effort: 'high', permission_mode: 'manual' }));
    } finally { act(() => root.unmount()); }
  });

  it('memória do aparelho não põe provedor, modelo e esforço no pedido', async () => {
    localStorage.setItem('create.choices.v1:server-b', '{"provider":"codex","model":"sol","effort":"high","codexAccount":"work"}');
    calls.providers.mockResolvedValue({ claude: { disponivel: true }, codex: { disponivel: true } });
    calls.models.mockImplementation(async (_server, provider) => provider === 'codex'
      ? { kind: 'codex', reduced: false, models: [{ id: 'sol', name: 'Sol', efforts: ['low', 'high'] }] }
      : { kind: 'claude', reduced: false, models: [{ id: 'sol', name: 'Sol' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'claude', model: null, effort: null }));
    } finally { act(() => root.unmount()); }
  });

  it('modelo e esforço lembrados no aparelho não vão no pedido sem padrão do servidor', async () => {
    localStorage.setItem('create.choices.v1:server-b', JSON.stringify({ provider: 'claude', model: 'sonnet', effort: 'low' }));
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'sonnet', name: 'Sonnet' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ model: null, effort: null }));
    } finally { act(() => root.unmount()); }
  });

  // Trava da abertura única, como a do desktop (default_tests.rs): qualquer preferência do aparelho, de hoje
  // ou nova, responde com um valor ligado, e o pedido tem de sair igual. O módulo é recarregado porque os
  // stores leem a preferência ao carregar. Cobre o que passa por stores/prefs; SecureStore fica de fora.
  const openingWith = async (provider: 'claude' | 'codex', value?: string) => {
    calls.saved = (key) => /^create\.(machine|project|attempt)\.v1/.test(key) || /draft/i.test(key) ? undefined : value;
    vi.resetModules();
    calls.create.mockClear();
    localStorage.clear();
    const { CreateSessionSheet: Sheet } = await import('./CreateSessionSheet');
    const container = document.createElement('div');
    const root = createRoot(container);
    try {
      await act(async () => root.render(createElement(Sheet)));
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      if (provider === 'codex') {
        await openSettings(container);
        await act(async () => button(container, 'Codex')!.click());
        await closePanel(container, 'composer_session_settings');
      }
      await send(container);
      expect(calls.create).toHaveBeenCalledTimes(1);
      return calls.create.mock.calls[0][1];
    } finally {
      act(() => root.unmount());
      calls.saved = () => undefined;
    }
  };
  for (const provider of ['claude', 'codex'] as const) {
    it(`o pedido de abertura não muda com nada guardado no aparelho: ${provider}`, async () => {
      const plain = await openingWith(provider);
      const everyField = JSON.stringify(Object.fromEntries(['provider', 'config_dir', 'configDir', 'codex_account', 'codexAccount', 'engine', 'model',
        'effort', 'service_tier', 'serviceTier', 'permission_mode', 'permissionMode', 'subagent_model', 'subagentModel', 'code_mode', 'codeMode', 'jev',
        'headless'].map((key) => [key, /mode$|jev|headless/i.test(key) && !/permission/i.test(key) ? true : 'guardado'])));
      for (const value of ['1', 'true', 'false', 'on', 'priority', everyField]) {
        expect(await openingWith(provider, value), value).toEqual(plain);
      }
    }, 60_000);
  }

  it('modo de execução vem do servidor e só vai no pedido quando a pessoa escolhe', async () => {
    localStorage.setItem('create.choices.v1:server-b', JSON.stringify({ headless: true }));
    calls.config.mockResolvedValue({ campos: { headless_default: { valor: false, definido: true, origem: 'app' } }, somente_leitura: {} });
    const { container, root } = await renderSheet(false, false);
    try {
      await send(container);
      expect(calls.create.mock.calls.at(-1)?.[1]).not.toHaveProperty('headless');
      expect(button(container, 'criar_modo_exec: criar_modo_exec_tmux')).toBeTruthy();
    } finally { act(() => root.unmount()); }
  });

  it('sem o modo do servidor lido, não cria nem mostra um modo; escolher o modo destrava', async () => {
    calls.config.mockReturnValue(new Promise(() => {}));
    const { container, root } = await renderSheet(false, false);
    try {
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
      expect(button(container, 'criar_modo_exec: criar_modo_exec_headless')).toBeUndefined();
      await act(async () => button(container, 'criar_modo_exec: comum_carregando')!.click());
      await act(async () => button(container, 'criar_modo_exec_tmux')!.click());
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ headless: false }));
    } finally { act(() => root.unmount()); }
  });

  it('falha ao ler o modo do servidor aparece na tela e segura a criação até escolher o modo', async () => {
    calls.config.mockRejectedValue(new Error('config-failed'));
    const { container, root } = await renderSheet(false, false);
    try {
      expect(container.textContent).toContain('config-failed');
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
      await act(async () => button(container, 'criar_modo_exec: comum_carregando')!.click());
      await act(async () => button(container, 'criar_modo_exec_headless')!.click());
      expect(container.textContent).not.toContain('config-failed');
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ headless: true }));
    } finally { act(() => root.unmount()); }
  });

  it('leitura do modo cancelada pelo sistema é refeita ao voltar ao app', async () => {
    calls.config.mockRejectedValueOnce(nativeCanceled());
    const { container, root } = await renderSheet(false, false);
    try {
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
      await appState('background');
      await appState('active');
      await send(container);
      expect(calls.config).toHaveBeenCalledTimes(2);
      expect(calls.create.mock.calls.at(-1)?.[1]).not.toHaveProperty('headless');
    } finally { await act(async () => root.unmount()); }
  });

  it('convidado não lê a configuração do dono e cria sem modo: o servidor decide', async () => {
    calls.me.mockResolvedValue({ role: 'guest', name: 'g' });
    calls.config.mockRejectedValue(Object.assign(new Error('403'), { status: 403 }));
    const { container, root } = await renderSheet(false, false);
    try {
      expect(calls.config).not.toHaveBeenCalled();
      await send(container);
      expect(calls.create.mock.calls.at(-1)?.[1]).not.toHaveProperty('headless');
    } finally { act(() => root.unmount()); }
  });

  it('falha ao ler o padrão bloqueia a criação e permite tentar novamente', async () => {
    calls.defaults.mockRejectedValueOnce(new Error('read-failed'));
    const { container, root } = await renderSheet(false, false);
    try {
      expect(container.textContent).toContain('default_failed:read-failed');
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
      await act(async () => button(container, 'native_retry')!.click());
      await send(container);
      expect(calls.create).toHaveBeenCalledOnce();
    } finally { act(() => root.unmount()); }
  });

  it('motor do Claude não impede abrir uma sessão de outro provedor', async () => {
    calls.engines.mockResolvedValue({ motores: { proxy: { label: 'Proxy', model: 'sol' } } });
    calls.defaults.mockImplementation(async (_server, provider, engine) => {
      if (provider !== 'claude' && engine) throw new Error('invalid-scope');
      return null;
    });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'native_claude_provider_picker')!.click());
      await act(async () => button(container, 'Proxy')!.click());
      await act(async () => button(container, 'Pi')!.click());
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'pi', engine: null }));
    } finally { act(() => root.unmount()); }
  });

  it.each([false, true])('busca conserva resultados das outras raízes quando uma falha (compacto=%s)', async (compact) => {
    calls.roots.mockResolvedValue([{ name: 'Repo', path: '/repo' }, { name: 'Outros', path: '/other' }]);
    calls.scan.mockImplementation(async (_server, root) => root === '/other'
      ? { entries: [], error: 'permission_denied' } : { entries: [{ name: 'destino', path: '/repo/destino' }] });
    const container = document.createElement('div');
    const root = createRoot(container);
    const { CwdPicker } = await import('./CwdPicker');
    await act(async () => root.render(createElement(CwdPicker, { server, onPick: vi.fn(), compact, autoSelect: false })));
    try {
      const search = container.querySelector<HTMLTextAreaElement>('[aria-label="native_create_search"]')!;
      await act(async () => { search.value = 'destino'; search.dispatchEvent(new Event('input', { bubbles: true })); });
      expect(button(container, 'destino')).toBeDefined();
      expect(container.textContent).toContain('Outros: sem_permissao');
      calls.scan.mockResolvedValue({ entries: [] });
      await act(async () => button(container, 'native_retry')!.click());
      expect(container.textContent).not.toContain('Outros: sem_permissao');
    } finally { act(() => root.unmount()); }
  });

  it.each([false, true])('limpar busca com raiz inacessível restaura o estado vazio da pasta (compacto=%s)', async (compact) => {
    calls.roots.mockResolvedValue([{ name: 'Repo', path: '/repo' }, { name: 'Outros', path: '/other' }]);
    calls.scan.mockImplementation(async (_server, root) => root === '/other'
      ? { entries: [], error: 'permission_denied' } : { entries: [] });
    const container = document.createElement('div');
    const root = createRoot(container);
    const { CwdPicker } = await import('./CwdPicker');
    await act(async () => root.render(createElement(CwdPicker, { server, onPick: vi.fn(), compact, autoSelect: false })));
    try {
      const search = container.querySelector<HTMLTextAreaElement>('[aria-label="native_create_search"]')!;
      await act(async () => { search.value = 'destino'; search.dispatchEvent(new Event('input', { bubbles: true })); });
      expect(container.textContent).toContain('Outros: sem_permissao');
      await act(async () => { search.value = ''; search.dispatchEvent(new Event('input', { bubbles: true })); });
      expect(container.textContent).toContain('native_create_no_subfolders');
      expect(container.textContent).not.toContain('Outros: sem_permissao');
    } finally { act(() => root.unmount()); }
  });

  it.each([false, true])('busca encontra pasta em outra aba e preserva a raiz (compacto=%s)', async (compact) => {
    calls.roots.mockResolvedValue([{ name: 'Repo', path: '/repo' }, { name: 'Outros', path: '/other' }]);
    calls.scan.mockImplementation(async (_server, root) => ({ entries: root === '/other'
      ? [{ name: 'destino', path: '/other/destino', is_git: true }] : [] }));
    const container = document.createElement('div');
    const root = createRoot(container);
    const onPick = vi.fn();
    const { CwdPicker } = await import('./CwdPicker');
    await act(async () => root.render(createElement(CwdPicker, { server, onPick, compact, autoSelect: false })));
    try {
      const search = container.querySelector<HTMLTextAreaElement>('[aria-label="native_create_search"]')!;
      await act(async () => { search.value = 'destino'; search.dispatchEvent(new Event('input', { bubbles: true })); });
      expect(button(container, 'destino')).toBeDefined();
      await act(async () => button(container, 'destino')!.click());
      expect(onPick).toHaveBeenLastCalledWith('/other/destino', '/other');
    } finally { act(() => root.unmount()); }
  });

  it('o + abre a pasta gravada mesmo quando a releitura das raízes falha', async () => {
    const m = await import('@hangar/core/src/paraglide/messages');
    let saved = false;
    calls.roots.mockImplementation(async () => { if (saved) throw new Error('offline'); return [{ name: 'Repo', path: '/repo' }]; });
    calls.addRoot.mockImplementation(async () => { saved = true; return { name: 'novo', path: '/novo' }; });
    const container = document.createElement('div');
    const root = createRoot(container);
    const onPick = vi.fn();
    const { CwdPicker } = await import('./CwdPicker');
    await act(async () => root.render(createElement(CwdPicker, { server, onPick, autoSelect: false })));
    try {
      await act(async () => button(container, m.native_create_add_root())!.click());
      const field = container.querySelector<HTMLInputElement>(`[aria-label="${m.mobile_create_add_root_path()}"]`)!;
      await act(async () => { field.value = '~/novo'; field.dispatchEvent(new Event('input', { bubbles: true })); });
      await act(async () => button(container, m.native_create_add_root_add())!.click());
      expect(calls.addRoot).toHaveBeenCalledWith(server, '~/novo');
      expect(onPick).toHaveBeenLastCalledWith('/novo', '/novo');
      expect(container.querySelector(`[aria-label="${m.mobile_create_add_root_path()}"]`)).toBeNull();
    } finally { act(() => root.unmount()); }
  });

  it.each([
    ['roots', 'active', false], ['roots', 'active', true], ['roots', 'focus', false], ['roots', 'focus', true],
    ['scan', 'active', false], ['scan', 'active', true], ['scan', 'focus', false], ['scan', 'focus', true],
  ] as const)('retomada de pasta repete só %s cancelado por %s (tardio=%s)', async (operation, event, late) => {
    const pending = deferred<never>();
    calls[operation].mockReturnValueOnce(pending.promise);
    const { container, root } = await renderSheet(false, false);
    const focus = async (value: boolean) => {
      calls.focused = value;
      await act(async () => root.render(createElement(CreateSessionSheet)));
    };
    try {
      if (event === 'active') await appState('background');
      else await focus(false);
      if (!late) await act(async () => pending.reject(nativeCanceled()));
      if (event === 'active') await appState('active');
      else await focus(true);
      if (late) await act(async () => pending.reject(nativeCanceled()));
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      expect(container.textContent).not.toContain('native_network_error');
      expect(calls.roots).toHaveBeenCalledTimes(operation === 'roots' ? 2 : 1);
      expect(calls.scan).toHaveBeenCalledTimes(operation === 'scan' ? 2 : 1);
      await appState('active');
      await act(async () => root.render(createElement(CreateSessionSheet)));
      expect(calls[operation]).toHaveBeenCalledTimes(2);
    } finally { await act(async () => root.unmount()); }
  });

  it('retomada de pasta não entra em loop se o cancelamento persistir', async () => {
    calls.roots.mockRejectedValue(nativeCanceled());
    const { container, root } = await renderSheet(false, false);
    try {
      await appState('background');
      await appState('active');
      expect(calls.roots).toHaveBeenCalledTimes(2);
      expect(container.textContent).toContain('native_network_error');
      await appState('active');
      await appState('active');
      expect(calls.roots).toHaveBeenCalledTimes(2);
    } finally { await act(async () => root.unmount()); }
  });

  it('retomada de scan inicial não repete raiz com resposta HTTP anterior', async () => {
    calls.roots.mockResolvedValue([{ name: 'Missing', path: '/missing' }, { name: 'Repo', path: '/repo' }]);
    calls.scan.mockResolvedValueOnce({ entries: [], error: 'not_found' }).mockRejectedValueOnce(nativeCanceled());
    const { container, root } = await renderSheet(false, false);
    try {
      await appState('background');
      await appState('active');
      expect(calls.scan.mock.calls.filter((call) => call[1] === '/missing')).toHaveLength(1);
      expect(calls.scan.mock.calls.filter((call) => call[1] === '/repo')).toHaveLength(2);
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      expect(calls.roots).toHaveBeenCalledTimes(1);
    } finally { await act(async () => root.unmount()); }
  });

  it('scan inicial mantém tentativa manual na pasta lembrada sem repetir raízes', async () => {
    localStorage.setItem('create.project.v1:server-b', '{"root":"/repo","cwd":"/repo/child"}');
    calls.scan.mockRejectedValueOnce(new TypeError('Network request failed'));
    const { container, root } = await renderSheet(false, false);
    try {
      expect(container.textContent).toContain('native_network_error');
      expect(button(container, 'native_retry')).toBeTruthy();
      await act(async () => button(container, 'native_retry')!.click());
      expect(button(container, 'native_new_chat_folder: child')).toBeTruthy();
      expect(calls.roots).toHaveBeenCalledTimes(1);
      expect(calls.scan).toHaveBeenLastCalledWith(server, '/repo', '/repo/child', expect.any(AbortSignal));
    } finally { await act(async () => root.unmount()); }
  });

  it('retomada de scan aberto preserva caminho e não repete raízes', async () => {
    const { container, root } = await renderSheet(false, false);
    calls.scan.mockRejectedValueOnce(nativeCanceled());
    try {
      await openFolder(container);
      expect(container.textContent).toContain('native_network_error');
      const reads = calls.roots.mock.calls.length;
      const scans = calls.scan.mock.calls.length;
      await appState('background');
      await appState('active');
      expect(container.textContent).not.toContain('native_network_error');
      expect(useFolderButton(container)).toBeTruthy();
      expect(calls.roots).toHaveBeenCalledTimes(reads);
      expect(calls.scan).toHaveBeenCalledTimes(scans + 1);
      expect(calls.scan).toHaveBeenLastCalledWith(server, '/repo', '/repo', expect.any(AbortSignal));
    } finally { await act(async () => root.unmount()); }
  });

  it.each((['configs', 'engines', 'providers', 'models', 'accounts'] as const).flatMap((operation) =>
    (['active', 'focus'] as const).flatMap((event) => [false, true].map((late) => ({ operation, event, late }))),
  ))('retomada de catálogo recupera $operation por $event (tardio=$late)', async ({ operation, event, late }) => {
    const pending = deferred<never>();
    calls[operation].mockReturnValueOnce(pending.promise);
    const { container, root } = await renderSheet(false, operation === 'accounts');
    const focus = async (value: boolean) => {
      calls.focused = value;
      await act(async () => root.render(createElement(CreateSessionSheet)));
    };
    try {
      if (event === 'active') await appState('background');
      else await focus(false);
      if (!late) await act(async () => pending.reject(nativeCanceled()));
      if (event === 'active') await appState('active');
      else await focus(true);
      if (late) await act(async () => pending.reject(nativeCanceled()));
      expect(calls[operation]).toHaveBeenCalledTimes(2);
      expect(container.textContent).not.toContain('native_network_error');
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      const counts = [calls.configs, calls.engines, calls.providers, calls.models, calls.accounts].map((load) => load.mock.calls.length);
      await appState('active');
      await act(async () => root.render(createElement(CreateSessionSheet)));
      expect([calls.configs, calls.engines, calls.providers, calls.models, calls.accounts].map((load) => load.mock.calls.length)).toEqual(counts);
    } finally { await act(async () => root.unmount()); }
  });

  it('retomada de providers preserva provider, modelo e esforço escolhidos', async () => {
    calls.providers.mockRejectedValueOnce(nativeCanceled()).mockResolvedValue({
      claude: { disponivel: true, default: true }, codex: { disponivel: true, default: false },
    });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, models: [{ id: 'sol', name: 'Sol', efforts: ['low', 'high'] }] });
    const { container, root } = await renderSheet(false, true);
    try {
      await openSettings(container);
      await act(async () => button(container, 'Sol')!.click());
      await setReasoning(container, 'reasoning_level_high');
      expect(button(container, 'composer_session_settings')!.getAttribute('aria-valuetext')).toContain('Sol, high');
      await appState('background');
      await appState('active');
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({
        cwd: '/repo', provider: 'codex', codex_account: 'work', model: 'sol', effort: 'high',
      }));
      expect(calls.providers).toHaveBeenCalledTimes(2);
    } finally { await act(async () => root.unmount()); }
  });

  it('retomada de engines conserva escolhas e HTTP de configs sem refazer os outros catálogos', async () => {
    calls.configs.mockRejectedValue(Object.assign(new Error('500: fetch failed no servidor (configs_failed)'), { status: 500, code: 'configs_failed' }));
    calls.engines.mockRejectedValueOnce(nativeCanceled());
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'Opus')!.click());
      await setReasoning(container, 'reasoning_level_high');
      await openOptions(container);
      await act(async () => {
        const field = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="comum_nome"]')!;
        field.value = 'kept-name';
        field.dispatchEvent(new Event('input', { bubbles: true }));
      });
      await act(async () => button(container, 'criar_modo_exec: criar_modo_exec_headless')!.click());
      await act(async () => button(container, 'criar_modo_exec_tmux')!.click());
      await appState('background');
      await appState('active');
      expect(calls.engines).toHaveBeenCalledTimes(2);
      expect(calls.configs).toHaveBeenCalledTimes(1);
      expect(calls.providers).toHaveBeenCalledTimes(1);
      expect(calls.models).toHaveBeenCalledTimes(1);
      expect(container.textContent).toContain('500: fetch failed no servidor (configs_failed)');
      await send(container, 'kept-draft');
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({
        cwd: '/repo', name: 'kept-name', provider: 'claude', model: 'opus', effort: 'high', headless: false,
      }));
    } finally { await act(async () => root.unmount()); }
  });

  it('retomada de pasta na primeira chegada de foco recupera carga iniciada fora da tela', async () => {
    calls.focused = false;
    calls.roots.mockRejectedValueOnce(nativeCanceled());
    const { container, root } = await renderSheet(false, false);
    try {
      calls.focused = true;
      await act(async () => root.render(createElement(CreateSessionSheet)));
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      expect(calls.roots).toHaveBeenCalledTimes(2);
    } finally { await act(async () => root.unmount()); }
  });

  it.each(['roots', 'scan', 'configs', 'engines', 'providers', 'models', 'accounts'] as const)(
    'cancelamento nativo traduz erro de %s sem expor Swift', async (operation) => {
      const message = 'fetch failed: FetchRequestCanceledException: Fetch request has been canceled (at Expo/NativeResponse.swift:63)';
      calls[operation].mockRejectedValue(new Error(message));
      const { container, root } = await renderSheet(false, operation === 'accounts');
      try {
        expect(container.textContent).toContain('native_network_error');
        expect(container.textContent).not.toContain(message);
        expect(container.textContent).not.toContain('NativeResponse.swift');
      } finally { await act(async () => root.unmount()); }
    },
  );

  it.each([
    new DOMException('aborted', 'AbortError'), new DOMException('timed out', 'TimeoutError'),
    new TypeError('Network request failed'), new TypeError('Failed to fetch'), new Error('fetch failed'),
    new TypeError('Load failed'), new Error('NetworkError when attempting to fetch resource.'),
  ])('transporte traduz configs: %s', async (error) => {
    calls.configs.mockRejectedValue(error);
    const { container, root } = await renderSheet(false, false);
    try { expect(container.textContent).toContain('native_network_error'); }
    finally { await act(async () => root.unmount()); }
  });

  it.each([
    Object.assign(new Error('500: fetch failed no servidor'), { status: 500 }),
    new Error('500: fetch failed no servidor'),
    Object.assign(new Error('fetch failed no servidor (catalog_failed)'), { code: 'catalog_failed', envelope: { code: 'catalog_failed' } }),
    new Error('configuracao_local_invalida'),
  ])('preserva motivo HTTP ou local de configs: %s', async (error) => {
    calls.configs.mockRejectedValue(error);
    const { container, root } = await renderSheet(false, false);
    try { expect(container.textContent).toContain(error.message); }
    finally { await act(async () => root.unmount()); }
  });

  it.each((['roots', 'scan', 'configs', 'engines', 'providers', 'models', 'accounts'] as const).flatMap((operation) => [
    { operation, kind: 'status', error: Object.assign(nativeCanceled(), { status: 500 }), network: false },
    { operation, kind: 'envelope', error: Object.assign(nativeCanceled(), { code: 'server_failed', envelope: { code: 'server_failed' } }), network: false },
    { operation, kind: 'HTTP', error: new Error('500: fetch failed no servidor'), network: false },
    { operation, kind: 'timeout', error: new DOMException('timed out', 'TimeoutError'), network: true },
    { operation, kind: 'rede', error: new TypeError('Network request failed'), network: true },
  ]))('retomada não repete $operation por $kind nem apaga o motivo', async ({ operation, error, network }) => {
    calls[operation].mockRejectedValue(error);
    const { container, root } = await renderSheet(false, operation === 'accounts');
    try {
      const reads = calls[operation].mock.calls.length;
      await appState('background');
      await appState('active');
      calls.focused = false;
      await act(async () => root.render(createElement(CreateSessionSheet)));
      calls.focused = true;
      await act(async () => root.render(createElement(CreateSessionSheet)));
      expect(container.textContent).toContain(network ? 'native_network_error' : error.message);
      expect(calls[operation]).toHaveBeenCalledTimes(reads);
    } finally { await act(async () => root.unmount()); }
  });

  it.each((['roots', 'scan', 'configs', 'engines', 'providers', 'models', 'accounts'] as const).flatMap((operation) =>
    [false, true].map((late) => ({ operation, late })),
  ))('cleanup de destino descarta cancelamento de $operation (tardio=$late)', async ({ operation, late }) => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    const pending = deferred<never>();
    calls[operation].mockReturnValueOnce(pending.promise);
    const { container, root } = await renderSheet(false, operation === 'accounts');
    try {
      if (!late) await act(async () => pending.reject(nativeCanceled()));
      await act(async () => button(container, 'native_new_chat_machine: Servidor B')!.click());
      await act(async () => button(container, 'Servidor C')!.click());
      const counts = [calls.roots, calls.scan, calls.configs, calls.engines, calls.providers, calls.models, calls.accounts].map((load) => load.mock.calls.length);
      if (late) await act(async () => pending.reject(nativeCanceled()));
      await appState('background');
      await appState('active');
      expect(button(container, 'native_new_chat_machine: Servidor C')).toBeTruthy();
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      expect(container.textContent).not.toContain('native_network_error');
      expect([calls.roots, calls.scan, calls.configs, calls.engines, calls.providers, calls.models, calls.accounts].map((load) => load.mock.calls.length)).toEqual(counts);
    } finally { await act(async () => root.unmount()); }
    expect(calls.appListeners.size).toBe(0);
  });

  it.each([false, true])('cleanup ao desmontar descarta pendências e rejeição tardia (tardio=%s)', async (late) => {
    const pending = deferred<never>();
    calls.configs.mockReturnValueOnce(pending.promise);
    const { root } = await renderSheet(false, false);
    if (!late) await act(async () => pending.reject(nativeCanceled()));
    await act(async () => root.unmount());
    expect(calls.appListeners.size).toBe(0);
    if (late) await act(async () => pending.reject(nativeCanceled()));
    await appState('background');
    await appState('active');
    expect(calls.configs).toHaveBeenCalledTimes(1);
  });

  it('conta Codex lembrada no aparelho não substitui a padrão do servidor', async () => {
    localStorage.setItem('create.choices.v1:server-b', '{"codexAccount":"work"}');
    calls.accounts.mockResolvedValue([defaultAccount, connected]);
    const { container, root } = await renderSheet(false, true);
    try {
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'codex', codex_account: 'default' }));
    } finally { await act(async () => root.unmount()); }
  });

  it('cleanup de modelos por troca de conta não recupera a carga antiga', async () => {
    calls.accounts.mockResolvedValue([connected, defaultAccount]);
    const pending = deferred<never>();
    calls.models.mockImplementation((_server, provider, _engine, _config, account) => provider === 'codex' && account === 'work'
      ? pending.promise : Promise.resolve({ models: [], reduced: false }));
    const { container, root } = await renderSheet(false, true);
    try {
      await pickAccount(container, 'Trabalho');
      const oldRequest = calls.models.mock.calls.find((call) => call[4] === 'work')!;
      await pickAccount(container, 'Padrão');
      expect((oldRequest[5] as AbortSignal).aborted).toBe(true);
      await act(async () => pending.reject(nativeCanceled()));
      const reads = calls.models.mock.calls.length;
      await appState('background');
      await appState('active');
      expect(calls.models).toHaveBeenCalledTimes(reads);
      expect(container.textContent).not.toContain('native_network_error');
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'codex', codex_account: 'default' }));
    } finally { await act(async () => root.unmount()); }
  });

  it('cleanup do picker fechado ignora cancelamento tardio sem refazer scan', async () => {
    const { container, root } = await renderSheet(false, false);
    const pending = deferred<never>();
    calls.scan.mockReturnValueOnce(pending.promise);
    try {
      await openFolder(container);
      const scan = calls.scan.mock.calls.at(-1)!;
      await closePanel(container, 'native_new_chat_folder');
      expect((scan[3] as AbortSignal).aborted).toBe(true);
      await flushDismiss();
      await act(async () => pending.reject(nativeCanceled()));
      const reads = calls.scan.mock.calls.length;
      await appState('background');
      await appState('active');
      expect(calls.scan).toHaveBeenCalledTimes(reads);
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      expect(container.textContent).not.toContain('native_network_error');
    } finally { await act(async () => root.unmount()); }
  });

  it('cleanup de contas ao trocar provider ignora cancelamento tardio', async () => {
    const pending = deferred<never>();
    calls.accounts.mockReturnValueOnce(pending.promise);
    const { container, root } = await renderSheet();
    try {
      const signal = calls.accounts.mock.calls[0][1] as AbortSignal;
      await openSettings(container);
      await act(async () => button(container, 'Claude')!.click());
      expect(signal.aborted).toBe(true);
      await act(async () => pending.reject(nativeCanceled()));
      await appState('background');
      await appState('active');
      expect(calls.accounts).toHaveBeenCalledTimes(1);
      expect(container.textContent).not.toContain('native_network_error');
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'claude' }));
    } finally { await act(async () => root.unmount()); }
  });

  it.each(['claude', 'codex'])('retomada conserva conta e provider %s escolhidos manualmente', async (provider) => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    calls.accounts.mockResolvedValue([defaultAccount, connected]);
    calls.providers.mockRejectedValueOnce(nativeCanceled()).mockResolvedValue({
      claude: { disponivel: true, default: provider !== 'claude' }, codex: { disponivel: true, default: provider !== 'codex' },
    });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, provider === 'codex' ? 'Codex' : 'Claude')!.click());
      await closePanel(container, 'composer_session_settings');
      await pickAccount(container, provider === 'codex' ? 'Trabalho' : 'Conta B', provider === 'codex');
      const modelReads = calls.models.mock.calls.length;
      const configReads = calls.configs.mock.calls.length;
      const accountReads = calls.accounts.mock.calls.length;
      await appState('background');
      await appState('active');
      expect(calls.models).toHaveBeenCalledTimes(modelReads);
      expect(calls.configs).toHaveBeenCalledTimes(configReads);
      expect(calls.accounts).toHaveBeenCalledTimes(accountReads);
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining(provider === 'codex'
        ? { provider: 'codex', codex_account: 'work' } : { provider: 'claude', config_dir: '/b' }));
    } finally { await act(async () => root.unmount()); }
  });

  it('retomada de catálogo com cancelamento persistente espera outro retorno, sem loop', async () => {
    calls.engines.mockRejectedValue(nativeCanceled());
    const { container, root } = await renderSheet(false, false);
    try {
      await appState('background');
      await appState('active');
      await appState('active');
      await act(async () => root.render(createElement(CreateSessionSheet)));
      expect(calls.engines).toHaveBeenCalledTimes(2);
      expect(container.textContent).toContain('native_network_error');
    } finally { await act(async () => root.unmount()); }
  });

  it('home mantém campo, anexo e destino montados entre lista e criação, sem o cartão de uso', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    let focusRequest = 0;
    const show = async (mode: 'sessions' | 'newConversation') => act(async () => root.render(createElement(CreateSessionSheet, {
      home: { mode, focusRequest, onNewConversation: vi.fn(), sessions: createElement('div', { 'data-home-list': true }) },
    })));
    await show('sessions');
    expect(button(container, 'home_new_conversation')).toBeTruthy();
    const input = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="nova_conversa_placeholder"]')!;
    const focus = vi.spyOn(input, 'focus');
    expect(focus).not.toHaveBeenCalled();
    focusRequest++;
    await show('newConversation');
    expect(focus).toHaveBeenCalledTimes(1);
    // O uso saiu da tela inicial: fica no ícone de custos do cabeçalho.
    expect(container.querySelector('[data-home-usage]')).toBeNull();
    await act(async () => type(container, 'kept-draft'));
    expect(container.querySelector('[data-home-usage]')).toBeNull();
    await act(async () => button(container, 'composer_adicionar_ao_chat')!.click());
    await act(async () => button(container, 'pick-fixture')!.click());
    expect(container.textContent).toContain('fixture.png');
    const folder = button(container, 'native_new_chat_folder: repo');
    await show('sessions');
    expect(container.querySelector('textarea[aria-label="nova_conversa_placeholder"]')).toBe(input);
    focusRequest++;
    await show('newConversation');
    expect(input.value).toBe('kept-draft');
    expect(container.textContent).toContain('fixture.png');
    expect(button(container, 'native_new_chat_folder: repo')).toBe(folder);
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    await act(async () => root.unmount());
  });

  it('dois anexos escolhidos ficam os dois na caixa, e o envio sobe e cita os dois na ordem', async () => {
    const { container, root } = await renderSheet();
    for (const pick of ['pick-fixture', 'pick-second']) {
      await act(async () => button(container, 'composer_adicionar_ao_chat')!.click());
      await act(async () => button(container, pick)!.click());
    }
    expect(container.textContent).toContain('fixture.png');
    expect(container.textContent).toContain('second.zip');
    expect(container.querySelectorAll('[aria-label="board_remover_anexo"]').length).toBe(2);
    await send(container);
    for (let i = 0; i < 6; i++) await act(async () => Promise.resolve());
    expect(calls.create).toHaveBeenCalledTimes(1);
    expect(calls.upload.mock.calls.map((call) => [call[1], call[2].name])).toEqual([['nova', 'fixture.png'], ['nova', 'second.zip']]);
    expect(calls.send).toHaveBeenCalledExactlyOnceWith(server, 'nova', 'oi — 📎 board_imagem: /up/fixture.png 📎 board_arquivo: /up/second.zip');
    expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
    root.unmount();
  });

  it('a cópia lenta do primeiro anexo não troca a ordem, e o Enviar espera as cópias', async () => {
    let release!: () => void;
    vi.mocked(retainDraftAttachment).mockImplementationOnce((a) => new Promise((resolve) => { release = () => resolve(a); }));
    const { container, root } = await renderSheet();
    for (const pick of ['pick-fixture', 'pick-second']) {
      await act(async () => button(container, 'composer_adicionar_ao_chat')!.click());
      await act(async () => button(container, pick)!.click());
    }
    await send(container);
    expect(calls.create).not.toHaveBeenCalled();
    await act(async () => release());
    for (let i = 0; i < 6; i++) await act(async () => Promise.resolve());
    const text = container.textContent ?? '';
    expect(text.indexOf('fixture.png')).toBeGreaterThanOrEqual(0);
    expect(text.indexOf('fixture.png')).toBeLessThan(text.indexOf('second.zip'));
    await send(container);
    for (let i = 0; i < 6; i++) await act(async () => Promise.resolve());
    expect(calls.upload.mock.calls.map((call) => call[2].name)).toEqual(['fixture.png', 'second.zip']);
    root.unmount();
  });

  it('a cópia que termina depois da troca de máquina entra na tela nova, e o Enviar espera por ela', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    let release!: () => void;
    vi.mocked(retainDraftAttachment).mockImplementationOnce((a) => new Promise((resolve) => { release = () => resolve(a); }));
    const { container, root } = await renderSheet();
    await act(async () => button(container, 'composer_adicionar_ao_chat')!.click());
    await act(async () => button(container, 'pick-fixture')!.click());
    await act(async () => button(container, 'native_new_chat_machine: Servidor B')!.click());
    await act(async () => button(container, 'Servidor C')!.click());
    expect(button(container, 'native_new_chat_machine: Servidor C')).toBeTruthy();
    await send(container);
    expect(calls.create).not.toHaveBeenCalled();
    await act(async () => release());
    for (let i = 0; i < 6; i++) await act(async () => Promise.resolve());
    expect(container.textContent).toContain('fixture.png');
    await send(container);
    for (let i = 0; i < 6; i++) await act(async () => Promise.resolve());
    expect(calls.upload.mock.calls.map((call) => call[2].name)).toEqual(['fixture.png']);
    root.unmount();
  });

  it('duas telas de criação montadas juntas não dividem os anexos', async () => {
    const first = await renderSheet();
    const second = await renderSheet();
    await act(async () => button(first.container, 'composer_adicionar_ao_chat')!.click());
    await act(async () => button(first.container, 'pick-fixture')!.click());
    for (let i = 0; i < 6; i++) await act(async () => Promise.resolve());
    expect(first.container.textContent).toContain('fixture.png');
    expect(second.container.textContent).not.toContain('fixture.png');
    await act(async () => { first.root.unmount(); second.root.unmount(); });
  });

  it('recentes sob o título: três pastas da máquina sem a escolhida, e o toque escolhe e lembra a pasta', async () => {
    const session = (name: string, cwd: string, last_activity: number) => ({ name, cwd, last_activity, state: 'idle' });
    useSessions.setState({ byServerRecord: { [server.id]: [
      session('a', '/repo', 50), session('b', '/repo/web', 40), session('c', '~', 45), session('d', '/repo/api', 30),
      session('e', '/repo/web/', 20), session('f', '/repo/docs', 10), session('g', '/repo/old', 5),
    ] } } as never);
    const { container, root } = await renderSheet(false, false);
    try {
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      const recent = (path: string) => button(container, `native_new_chat_recent_aria:${path}`);
      // A escolhida, a pessoal e a repetida ficam de fora; só as três mais recentes entram.
      expect([...container.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'))
        .filter((label) => label?.startsWith('native_new_chat_recent_aria:'))).toEqual([
        'native_new_chat_recent_aria:/repo/web', 'native_new_chat_recent_aria:/repo/api', 'native_new_chat_recent_aria:/repo/docs',
      ]);
      expect(recent('/repo/api')!.textContent).toBe('api');
      await act(async () => recent('/repo/api')!.click());
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(button(container, 'native_new_chat_folder: api')).toBeTruthy();
      expect(localStorage.getItem('create.project.v1:server-b')).toBe('{"root":"/repo","cwd":"/repo/api"}');
      // A pasta deixada volta para a linha.
      expect(recent('/repo')).toBeTruthy();
      expect(recent('/repo/api')).toBeUndefined();
    } finally {
      useSessions.setState({ byServerRecord: {} } as never);
      await act(async () => root.unmount());
    }
  });

  it('recentes somem sem sessões na máquina', async () => {
    const { container, root } = await renderSheet(false, false);
    try {
      expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
      expect(container.textContent).not.toContain('native_new_chat_recents');
    } finally { await act(async () => root.unmount()); }
  });

  it('home inicia ditado pela faixa sem pedir teclado e transcreve ao voltar à lista', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    const onNewConversation = vi.fn(() => render('newConversation'));
    const render = (mode: 'sessions' | 'newConversation') => root.render(createElement(CreateSessionSheet, {
      home: { mode, focusRequest: 0, onNewConversation, sessions: createElement('div', { 'data-home-list': true }) },
    }));
    const show = async (mode: 'sessions' | 'newConversation') => act(async () => render(mode));
    await show('sessions');
    expect(button(container, 'home_new_conversation')).toBeTruthy();
    const input = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="nova_conversa_placeholder"]')!;
    const focus = vi.spyOn(input, 'focus');
    const mic = container.querySelector<HTMLButtonElement>('button[aria-label="composer_gravar_audio"]')!;
    await act(async () => mic.click());
    expect(onNewConversation).toHaveBeenCalledWith(false);
    expect(calls.startDictation).toHaveBeenCalledTimes(1);
    expect(calls.stopDictation).not.toHaveBeenCalled();
    expect(focus).not.toHaveBeenCalled();
    await show('sessions');
    expect(calls.stopDictation).toHaveBeenCalledTimes(1);
    expect(calls.transcribe).toHaveBeenCalledTimes(1);
    await show('newConversation');
    expect(input.value).toBe('spoken-fixture');
    await act(async () => root.unmount());
  });

  it('home conserva a máquina e recebe transcrição em voo quando o chat troca activeId', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    const transcription = deferred<{ text: string }>();
    calls.transcribe.mockReturnValueOnce(transcription.promise);
    const container = document.createElement('div');
    const root = createRoot(container);
    const home = { mode: 'newConversation' as const, focusRequest: 0, onNewConversation: vi.fn(), sessions: null };
    await act(async () => root.render(createElement(CreateSessionSheet, { home })));
    const input = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="nova_conversa_placeholder"]')!;
    await act(async () => button(container, 'composer_gravar_audio')!.click());
    await act(async () => button(container, 'composer_parar_gravacao')!.click());
    expect(calls.transcribe).toHaveBeenCalledTimes(1);
    calls.activeId = 'server-c';
    await act(async () => root.render(createElement(CreateSessionSheet, { home })));
    expect(container.querySelector('textarea[aria-label="nova_conversa_placeholder"]')).toBe(input);
    await act(async () => transcription.resolve({ text: 'kept-transcription' }));
    expect(input.value).toBe('kept-transcription');
    expect(button(container, 'native_new_chat_machine: Servidor B')).toBeTruthy();
    await act(async () => root.unmount());
  });

  it('home cancela pedido de foco pendente na transcrição antes da próxima abertura por mic', async () => {
    const transcription = deferred<{ text: string }>();
    calls.transcribe.mockReturnValueOnce(transcription.promise);
    const container = document.createElement('div');
    const root = createRoot(container);
    let focusRequest = 0;
    const onNewConversation = vi.fn((focus: boolean) => {
      if (focus) focusRequest++;
      render('newConversation');
    });
    const render = (mode: 'sessions' | 'newConversation'): void => root.render(createElement(CreateSessionSheet, {
      home: { mode, focusRequest, onNewConversation, sessions: null },
    }));
    const show = async (mode: 'sessions' | 'newConversation') => act(async () => render(mode));
    await show('newConversation');
    const input = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="nova_conversa_placeholder"]')!;
    const focus = vi.spyOn(input, 'focus');
    await act(async () => button(container, 'composer_gravar_audio')!.click());
    await act(async () => button(container, 'composer_parar_gravacao')!.click());
    await show('sessions');
    await act(async () => button(container, 'home_new_conversation')!.click());
    expect(focus).not.toHaveBeenCalled();
    await show('sessions');
    await act(async () => transcription.resolve({ text: 'spoken-fixture' }));
    const permission = deferred<void>();
    calls.startPending = permission.promise;
    await act(async () => button(container, 'composer_gravar_audio')!.click());
    expect(calls.startDictation).toHaveBeenCalledTimes(2);
    expect(focus).not.toHaveBeenCalled();
    await act(async () => permission.resolve());
    await act(async () => root.unmount());
  });

  it('abre a máquina em painel ancorado e não cria sessão ao trocar o destino', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    const { container, root } = await renderSheet(false, false);
    expect(container.querySelector('[aria-label="native_new_chat_machine"]')).toBeNull();
    await act(async () => type(container, 'rascunho entre máquinas'));
    await act(async () => button(container, 'native_new_chat_machine: Servidor B')!.click());
    expect(container.querySelector('[data-testid="folder-panel"][aria-label="native_new_chat_machine"]')).not.toBeNull();
    await act(async () => button(container, 'Servidor C')!.click());
    expect(button(container, 'native_new_chat_machine: Servidor C')).toBeTruthy();
    expect(container.querySelector('[data-testid="folder-panel"]')).toBeNull();
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    expect((container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement).value).toBe('rascunho entre máquinas');
    await act(async () => button(container, 'nova_conversa_enviar')!.click());
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
    expect(calls.create).toHaveBeenCalledExactlyOnceWith(calls.target, expect.objectContaining({ cwd: '/repo' }));
    expect(calls.send).toHaveBeenCalledWith(calls.target, 'nova', 'rascunho entre máquinas');
    root.unmount();
  });

  it.each([
    { defaultModel: 'sol', alias: false, active: false, available: true },
    { defaultModel: undefined, alias: false, active: true, available: false },
    { defaultModel: undefined, alias: false, active: false, available: false },
    { defaultModel: undefined, alias: true, active: false, available: false },
  ])('Fast fixa somente padrão Codex identificado: $defaultModel / alias=$alias / active=$active', async ({ defaultModel, alias, active, available }) => {
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, default: defaultModel, models: [
      { id: alias ? 'default' : 'sol', name: 'Sol', active, context_length: 272000,
        efforts: ['low', 'high'], default_effort: 'low', service_tiers: [{ id: 'priority', hidden: false }] },
    ] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await openOptions(container);
    const fast = speedRadio(container, 'native_ctl_fast')!;
    expect(fast.disabled).toBe(!available);
    await act(async () => fast.click());
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.mutate).not.toHaveBeenCalled();
    await send(container);
    if (available) expect(calls.create.mock.calls[0][1]).toMatchObject({ model: 'sol', service_tier: 'priority' });
    else {
      expect(calls.create.mock.calls[0][1].model).toBeNull();
      expect(calls.create.mock.calls[0][1]).not.toHaveProperty('service_tier');
    }
    root.unmount();
  });

  it('contas Claude tardias não recarregam nem apagam escolhas do catálogo Codex', async () => {
    const configs = deferred<{ path: string; label: string; active: boolean }[]>();
    calls.configs.mockReturnValue(configs.promise);
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, models: [
      { id: 'sol', name: 'Sol', efforts: ['low', 'high'], default_effort: 'low', service_tiers: [{ id: 'priority' }] },
    ] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'Sol')!.click());
    await setReasoning(container, 'reasoning_level_high');
    await openOptions(container);
    await act(async () => speedRadio(container, 'native_ctl_fast')!.click());
    const codexReads = calls.models.mock.calls.filter((call) => call[1] === 'codex').length;
    await act(async () => configs.resolve([{ path: '/late-claude', label: 'Conta tardia', active: true }]));
    expect(calls.models.mock.calls.filter((call) => call[1] === 'codex')).toHaveLength(codexReads);
    expect(speedRadio(container, 'native_ctl_fast')!.getAttribute('aria-checked')).toBe('true');
    expect(button(container, 'composer_session_settings')!.getAttribute('aria-valuetext')).toContain('Sol, high');
    await send(container);
    expect(calls.create).toHaveBeenCalledExactlyOnceWith(server, expect.objectContaining({
      provider: 'codex', model: 'sol', effort: 'high', service_tier: 'priority', codex_account: 'work',
    }));
    root.unmount();
  });

  it.each([
    { closing: 'recolher', failure: false }, { closing: 'fechar', failure: false },
    { closing: 'recolher', failure: true }, { closing: 'fechar', failure: true },
  ])('contexto global termina a escrita após $closing extras, com erro=$failure', async ({ closing, failure }) => {
    const post = deferred<Response>();
    calls.contextFetch.mockImplementation(async (_url, init) => init?.method === 'POST'
      ? post.promise : new Response(JSON.stringify({ contexto_estendido: true })));
    const { container, root } = await renderSheet();
    try {
      await openOptions(container);
      const contextSwitch = () => container.querySelector<HTMLButtonElement>('[role="switch"][aria-label="codex_contexto_titulo"]')!;
      expect(contextSwitch().getAttribute('aria-checked')).toBe('true');
      await act(async () => contextSwitch().click());
      const write = calls.contextFetch.mock.calls.find((call) => call[1]?.method === 'POST')!;
      expect(write[0]).toBe('https://b.local/api/harness/codex/opcoes');
      expect(write[1].body).toBe('{"contexto_estendido":false}');
      if (closing === 'recolher') await act(async () => button(container, 'comum_voltar')!.click());
      else await closePanel(container, 'composer_session_settings');
      expect((write[1].signal as AbortSignal).aborted).toBe(false);
      await act(async () => type(container, 'mensagem aguardando contexto'));
      expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
      await act(async () => post.resolve(failure
        ? new Response(JSON.stringify({ detail: 'context-write-failed' }), { status: 500 })
        : new Response(JSON.stringify({ contexto_estendido: false }))));
      expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(false);
      if (failure) expect(container.textContent).toContain('context-write-failed');
      await openOptions(container);
      expect(contextSwitch().getAttribute('aria-checked')).toBe(String(failure));
      if (failure) expect(container.textContent).toContain('context-write-failed');
      expect(calls.contextFetch.mock.calls.filter((call) => call[1]?.method === 'GET')).toHaveLength(1);
      expect(calls.create).not.toHaveBeenCalled();
    } finally { await act(async () => root.unmount()); }
  });

  it('fechar contexto cancela só GET e uma leitura antiga não vence a reabertura', async () => {
    const oldRead = deferred<Response>();
    calls.contextFetch.mockReturnValueOnce(oldRead.promise)
      .mockImplementation(async () => new Response(JSON.stringify({ contexto_estendido: false })));
    const { container, root } = await renderSheet();
    try {
      await openOptions(container);
      const readSignal = calls.contextFetch.mock.calls[0][1].signal as AbortSignal;
      await closePanel(container, 'composer_session_settings');
      expect(readSignal.aborted).toBe(true);
      await openOptions(container);
      await act(async () => oldRead.resolve(new Response(JSON.stringify({ contexto_estendido: true }))));
      expect(container.querySelector('[role="switch"][aria-label="codex_contexto_titulo"]')!.getAttribute('aria-checked')).toBe('false');
      expect(calls.contextFetch.mock.calls.every((call) => call[1]?.method === 'GET')).toBe(true);
    } finally { await act(async () => root.unmount()); }
  });

  it('voltar à linha Padrão após Fast limpa tier e conserva model null no envio', async () => {
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, default: 'sol', models: [
      { id: 'sol', name: 'Sol', efforts: ['high'], service_tiers: [{ id: 'priority' }] },
    ] });
    const { container, root } = await renderSheet(false, false);
    await openOptions(container);
    await act(async () => speedRadio(container, 'native_ctl_fast')!.click());
    await openSettings(container);
    await act(async () => button(container, 'criar_padrao')!.click());
    await send(container);
    expect(calls.create.mock.calls[0][1].model).toBeNull();
    expect(calls.create.mock.calls[0][1]).not.toHaveProperty('service_tier');
    root.unmount();
  });

  it('voltar a Normal omite service_tier sem desfazer o modelo escolhido', async () => {
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, models: [
      { id: 'sol', name: 'Sol', efforts: ['high'], service_tiers: [{ id: 'priority' }] },
    ] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'Sol')!.click());
    const fast = () => speedRadio(container, 'native_ctl_fast')!;
    const normal = () => speedRadio(container, 'native_ctl_speed_normal')!;
    await openOptions(container);
    await act(async () => fast().click());
    expect(fast().getAttribute('aria-checked')).toBe('true');
    await act(async () => normal().click());
    expect(fast().getAttribute('aria-checked')).toBe('false');
    await send(container);
    expect(calls.create.mock.calls[0][1].model).toBe('sol');
    expect(calls.create.mock.calls[0][1]).not.toHaveProperty('service_tier');
    root.unmount();
  });

  it('pílula abre modelos, provider e esforço reais; escolhas só saem ao Enviar', async () => {
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, models: [
      { id: 'sol', name: 'Sol', context_length: 272000, efforts: ['low', 'high'], default_effort: 'low', service_tiers: [{ id: 'priority', hidden: false }] },
      { id: 'mini', name: 'Mini', context: '128K', efforts: ['low'], default_effort: 'low', service_tiers: [] },
    ] });
    const { container, root } = await renderSheet(false, false);
    expect(button(container, 'Sol')).toBeUndefined();
    const chip = button(container, 'composer_session_settings');
    expect(chip).toBeTruthy();
    await act(async () => chip!.click());
    await act(async () => button(container, 'Codex')!.click());
    await act(async () => button(container, 'Sol')!.click());
    await setReasoning(container, 'reasoning_level_high');
    await openOptions(container);
    const fast = speedRadio(container, 'native_ctl_fast');
    expect(fast).not.toBeNull();
    await act(async () => fast!.click());
    expect(button(container, 'composer_session_settings')!.getAttribute('aria-valuetext')).toBe('Sol · 272K, high, native_ctl_fast');
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    expect(calls.mutate).not.toHaveBeenCalled();
    await closePanel(container, 'composer_session_settings');
    expect(button(container, 'Sol')).toBeUndefined();
    await send(container);
    expect(calls.create).toHaveBeenCalledExactlyOnceWith(server, expect.objectContaining({
      provider: 'codex', model: 'sol', effort: 'high', service_tier: 'priority', codex_account: 'work',
    }));
    root.unmount();
  });

  it.each([
    { tiers: [{ id: 'priority' }], available: true },
    { tiers: [{ id: 'priority', hidden: true }], available: false },
    { tiers: [], available: false },
  ])('Fast na criação usa apenas o modelo selecionado: $tiers', async ({ tiers, available }) => {
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, models: [
      { id: 'sol', name: 'Sol', efforts: ['high'], service_tiers: tiers },
      { id: 'other', name: 'Other', efforts: ['low'], service_tiers: [{ id: 'priority' }] },
    ] });
    const { container, root } = await renderSheet(false, false);
    expect(button(container, 'composer_session_settings')).toBeTruthy();
    await act(async () => button(container, 'composer_session_settings')!.click());
    await act(async () => button(container, 'Sol')!.click());
    await openOptions(container);
    const fast = speedRadio(container, 'native_ctl_fast');
    expect(fast).not.toBeNull();
    expect(fast!.disabled).toBe(!available);
    await act(async () => fast!.click());
    expect(calls.mutate).not.toHaveBeenCalled();
    await send(container);
    const payload = calls.create.mock.calls[0][1];
    if (available) expect(payload.service_tier).toBe('priority');
    else expect(payload).not.toHaveProperty('service_tier');
    root.unmount();
  });

  it('toque longo no microfone da criação abre o estilo sem criar nem enviar', async () => {
    const { container, root } = await renderSheet(false, false);
    const mic = button(container, 'composer_gravar_audio')!;
    await act(async () => mic.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true })));
    expect(container.querySelector('[role="dialog"][aria-label="ditado_estilo_titulo"]')).not.toBeNull();
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    root.unmount();
  });

  it('Mais opções abre como página do mesmo seletor e volta para a lista', async () => {
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    const panel = picker(container);
    expect(container.querySelector('[data-testid="folder-panel"]')).toBeNull();
    await act(async () => button(container, 'criar_mais_opcoes')!.click());
    expect(picker(container)).toBe(panel);
    expect(container.querySelector('textarea[aria-label="model_picker_search"]')).toBeNull();
    expect(container.querySelector('textarea[aria-label="comum_nome"]')).not.toBeNull();
    await act(async () => button(container, 'comum_voltar')!.click());
    expect(container.querySelector('textarea[aria-label="comum_nome"]')).toBeNull();
    expect(container.querySelector('textarea[aria-label="model_picker_search"]')).not.toBeNull();
    expect(picker(container)).toBe(panel);
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.mutate).not.toHaveBeenCalled();
    root.unmount();
  });

  it('extras do mesmo painel guardam nome, permissão e subagente só para o Enviar', async () => {
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [
      { id: 'opus', name: 'Opus', context_length: 1000000 }, { id: 'sonnet', name: 'Sonnet', context_length: 200000 },
    ] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'criar_mais_opcoes')!.click());
    expect(picker(container)).not.toBeNull();
    await act(async () => {
      const field = container.querySelector('textarea[aria-label="comum_nome"]') as HTMLTextAreaElement;
      field.value = 'conversa-local';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(button(container, 'criar_permissao')).toBeUndefined();
    await act(async () => button(container, 'criar_subagente_padrao')!.click());
    const subagents = container.querySelector<HTMLElement>('[data-testid="folder-panel"][aria-label="criar_subagente_padrao"]')!;
    await act(async () => button(subagents, 'Sonnet')!.click());
    await openSettings(container);
    await act(async () => button(container, 'criar_permissao')!.click());
    expect(button(container, 'permission_account_default')!.getAttribute('aria-checked')).toBe('true');
    await act(async () => button(container, 'native_mode_bypassPermissions')!.click());
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.mutate).not.toHaveBeenCalled();
    await send(container);
    expect(calls.create).toHaveBeenCalledExactlyOnceWith(server, expect.objectContaining({
      name: 'conversa-local', permission_mode: 'bypassPermissions', subagent_model: 'sonnet', model: null,
    }));
    root.unmount();
  });

  it('mantém indicador visível no Enviar enquanto a criação espera resposta', async () => {
    calls.create.mockReturnValue(new Promise(() => {}));
    const { container, root } = await renderSheet(false, false);
    await send(container);
    expect(button(container, 'nova_conversa_enviar')!.textContent).toBe('loading');
    root.unmount();
  });

  it.each([
    { provider: 'claude', motivo: 'nao_encontrado', reason: 'native_create_provider_missing:OMP' },
    { provider: 'codex', motivo: 'nao_encontrado', reason: 'native_create_provider_missing:OMP' },
    { provider: 'claude', motivo: 'sem_permissao', reason: 'native_create_provider_execution_denied:OMP' },
    { provider: 'codex', motivo: 'sem_permissao', reason: 'native_create_provider_execution_denied:OMP' },
    { provider: 'claude', motivo: null, reason: 'native_create_provider_missing:OMP' },
    { provider: 'codex', motivo: null, reason: 'native_create_provider_missing:OMP' },
  ])('traduz motivo da API para OMP indisponível com $provider ativo: $motivo', async ({ provider, motivo, reason }) => {
    calls.providers.mockResolvedValue({
      claude: { disponivel: true, motivo: null, default: provider === 'claude' },
      codex: { disponivel: true, motivo: null, default: provider === 'codex' },
      omp: { disponivel: false, motivo, default: false },
    });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      expect(container.textContent).not.toContain(reason);
      await act(async () => button(container, 'OMP')!.click());
      expect(container.textContent).toContain(reason);
      expect(container.textContent).not.toContain('nao_encontrado');
      expect(container.textContent).not.toContain('sem_permissao');
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider }));
    } finally { await act(async () => root.unmount()); }
  });

  it('mostra o motivo do provider indisponível sem permitir escolhê-lo', async () => {
    calls.providers.mockResolvedValue({ claude: { disponivel: true }, kimi: { disponivel: false, motivo: 'Kimi não instalado nesta máquina' } });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    expect(container.textContent).not.toContain('Kimi não instalado nesta máquina');
    await act(async () => button(container, 'Kimi')!.click());
    expect(container.textContent).toContain('Kimi não instalado nesta máquina');
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'claude' }));
    root.unmount();
  });

  it('seletor mostra os agentes ao lado e a aba escolhe o agente', async () => {
    calls.providers.mockResolvedValue({ claude: { disponivel: true, default: true }, omp: { disponivel: false, motivo: 'nao_encontrado' } });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      const agents = ['native_picker_favorites', 'Claude', 'Codex', 'Pi', 'Kimi', 'OMP', 'Antigravity', 'OpenCode'];
      expect([...container.querySelectorAll('button')].map((b) => b.getAttribute('aria-label') ?? '').filter((label) => agents.includes(label))).toEqual(agents);
      expect(container.textContent).not.toContain('native_create_provider_missing:OMP');
      // Busca sempre à vista, mesmo com poucos modelos.
      expect(container.querySelector('[aria-label="model_picker_search"]')).not.toBeNull();
      await act(async () => button(container, 'Pi')!.click());
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'pi' }));
    } finally { await act(async () => root.unmount()); }
  });

  it('modelo de outro agente achado na busca troca o agente e vai no pedido', async () => {
    calls.providers.mockResolvedValue({ claude: { disponivel: true, default: true }, codex: { disponivel: true } });
    calls.models.mockImplementation(async (_server, provider) => provider === 'codex'
      ? { kind: 'codex', reduced: false, models: [{ id: 'sol', name: 'Sol', efforts: ['low', 'high'] }] }
      : { kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] });
    calls.agentModels.mockResolvedValue({ loading: [], failed: [], agents: [
      { provider: 'codex', account: 'work', label: 'Work', credential: 'codex:work', models: [{ id: 'sol', name: 'Sol' }] },
    ] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      expect(button(container, 'Sol, Codex')).toBeUndefined();
      await act(async () => {
        const field = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="model_picker_search"]')!;
        field.value = 'sol';
        field.dispatchEvent(new Event('input', { bubbles: true }));
      });
      await act(async () => button(container, 'Sol, Codex')!.click());
      await settle();
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'codex', model: 'sol' }));
    } finally { await act(async () => root.unmount()); }
  });

  it('chip da conversa nova mostra o modelo e o esforço ao lado do logo', async () => {
    calls.defaults.mockResolvedValue({ model: 'opus', effort: 'high', permission: '' });
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      const chip = button(container, 'composer_session_settings')!;
      expect(chip.textContent).toContain('Opus');
      expect(chip.textContent).toContain('high');
    } finally { await act(async () => root.unmount()); }
  });

  it('os provedores do Claude ficam na aba deles, fora da lista e de Mais opções', async () => {
    calls.engines.mockResolvedValue({ motores: { proxy: { label: 'Proxy', model: 'sol' } } });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      expect(button(container, 'criar_claude_sua_conta')).toBeUndefined();
      await openOptions(container);
      expect(button(container, 'criar_claude_sua_conta')).toBeUndefined();
      await openSettings(container);
      await act(async () => button(container, 'native_claude_provider_picker')!.click());
      expect(button(container, 'criar_claude_sua_conta')!.getAttribute('aria-checked')).toBe('true');
      await act(async () => button(container, 'Codex')!.click());
      expect(button(container, 'native_claude_provider_picker')).toBeUndefined();
    } finally { await act(async () => root.unmount()); }
  });

  it('atualização que falha avisa e mantém a lista que já estava na tela', async () => {
    calls.models.mockResolvedValueOnce({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] }).mockRejectedValue(new Error('catalog-offline'));
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'native_voice_models_refresh')!.click());
      await settle();
      expect(picker(container)!.textContent).toContain('catalog-offline');
      expect(button(container, 'Opus')).toBeTruthy();
      expect(button(container, 'native_create_default_for_harness')!.disabled).toBe(false);
      expect(container.textContent).not.toContain('criar_abre_padrao');
    } finally { await act(async () => root.unmount()); }
  });

  it('atualização cancelada pelo sistema mantém lista e velocidade, também quando a repetição falha', async () => {
    calls.engines.mockResolvedValue({ motores: { local: { label: 'Motor local', model: 'sol' } } });
    calls.models.mockResolvedValue({ kind: 'engine', reduced: false, supports_fast: true, models: [{ id: 'sol', name: 'Sol', supports_fast: true }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'native_claude_provider_picker')!.click());
      await act(async () => button(container, 'Motor local')!.click());
      await closePanel(container, 'composer_session_settings');
      await openSettings(container);
      await act(async () => button(container, 'Sol, Motor local')!.click());
      await openOptions(container);
      await act(async () => speedRadio(container, 'native_ctl_fast')!.click());
      await openSettings(container);
      calls.models.mockRejectedValueOnce(nativeCanceled()).mockRejectedValue(new Error('catalog-offline'));
      const reads = calls.models.mock.calls.length;
      await act(async () => button(container, 'native_voice_models_refresh')!.click());
      await appState('background');
      await appState('active');
      await settle();
      expect(calls.models).toHaveBeenCalledTimes(reads + 2);
      expect(picker(container)!.textContent).toContain('catalog-offline');
      expect(button(container, 'Sol, Motor local')).toBeTruthy();
      await send(container);
      expect(calls.create.mock.calls[0][1]).toMatchObject({ model: 'sol', service_tier: 'priority' });
    } finally { await act(async () => root.unmount()); }
  });

  it('nível que o modelo deixa de ter na atualização não vai no pedido', async () => {
    calls.models.mockResolvedValueOnce({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus', efforts: ['low', 'xhigh'] }] })
      .mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus', efforts: ['low', 'high'] }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'Opus')!.click());
      await openSettings(container);
      await setReasoning(container, 'mobile_reasoning_extra');
      await act(async () => button(container, 'native_voice_models_refresh')!.click());
      await settle();
      await send(container);
      expect(calls.create.mock.calls[0][1]).toMatchObject({ model: 'opus', effort: null });
    } finally { await act(async () => root.unmount()); }
  });

  it('modelo que some na atualização deixa de ir no pedido, com aviso', async () => {
    calls.models.mockResolvedValueOnce({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }, { id: 'sonnet', name: 'Sonnet' }] })
      .mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'sonnet', name: 'Sonnet' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'Opus')!.click());
      await openSettings(container);
      await act(async () => button(container, 'native_voice_models_refresh')!.click());
      await settle();
      expect(picker(container)!.textContent).toContain('mobile_picker_model_missing');
      await send(container);
      expect(calls.create.mock.calls[0][1].model).toBeNull();
    } finally { await act(async () => root.unmount()); }
  });

  it('a barra do raciocínio começa no padrão, e voltar a ele não manda nível', async () => {
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      expect(reasoning(container)!.getAttribute('aria-valuetext')).toBe('criar_padrao');
      await setReasoning(container, 'mobile_reasoning_extra');
      await setReasoning(container, 'criar_padrao');
      await send(container);
      expect(calls.create.mock.calls[0][1].effort).toBeNull();
    } finally { await act(async () => root.unmount()); }
  });

  it('no Padrão do Codex a barra traz os níveis do modelo que ele abre, e escolher um fixa esse modelo', async () => {
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, default: 'sol', models: [{ id: 'sol', name: 'Sol', efforts: ['low', 'high'] }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await setReasoning(container, 'reasoning_level_high');
      await send(container);
      expect(calls.create.mock.calls[0][1]).toMatchObject({ model: 'sol', effort: 'high' });
    } finally { await act(async () => root.unmount()); }
  });

  it('Permissão abre na mesma folha, marca o modo escolhido e volta sozinha para a lista', async () => {
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      const panel = picker(container);
      await act(async () => button(container, 'criar_permissao')!.click());
      expect(container.querySelector('textarea[aria-label="model_picker_search"]')).toBeNull();
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
      await act(async () => button(container, 'native_mode_plan')!.click());
      expect(button(container, 'native_mode_plan')!.getAttribute('aria-checked')).toBe('true');
      await act(async () => { vi.runOnlyPendingTimers(); });
      expect(picker(container)).toBe(panel);
      expect(container.querySelector('textarea[aria-label="model_picker_search"]')).not.toBeNull();
      expect(button(container, 'criar_permissao')!.getAttribute('aria-valuetext')).toBe('native_mode_plan');
      expect(calls.create).not.toHaveBeenCalled();
    } finally { vi.useRealTimers(); await act(async () => root.unmount()); }
  });

  it('agente que não abre com um modo escolhido não mostra Permissão', async () => {
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'Codex')!.click());
      expect(button(container, 'criar_permissao')).toBeUndefined();
      expect(button(container, 'criar_mais_opcoes')).toBeTruthy();
    } finally { await act(async () => root.unmount()); }
  });

  it('as linhas trazem a descrição do catálogo, e o botão ao lado do Claude relê a lista', async () => {
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [
      { id: 'default', name: 'Default (recommended)', desc: 'account-default' }, { id: 'opus', name: 'Opus', desc: 'complex-work' },
    ] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      expect(button(container, 'criar_padrao')!.textContent).toContain('mobile_picker_default_saved');
      expect(button(container, 'Default (recommended)')!.textContent).toContain('account-default');
      expect(button(container, 'Opus')!.textContent).toContain('complex-work');
      await act(async () => button(container, 'native_voice_models_refresh')!.click());
      await settle();
      expect(calls.models.mock.calls.at(-1)!.slice(-2)).toEqual([undefined, true]);
      await act(async () => button(container, 'Codex')!.click());
      expect(button(container, 'native_voice_models_refresh')).toBeUndefined();
    } finally { await act(async () => root.unmount()); }
  });

  it('caixa de padrão grava a escolha no servidor, espelha no Claude e desmarcar apaga', async () => {
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'Opus')!.click());
      const check = () => button(container, 'native_create_default_for_harness')!;
      expect(check().getAttribute('aria-checked')).toBe('false');
      await act(async () => check().click());
      await settle();
      const value = { model: 'opus', effort: '', permission: '' };
      expect(calls.saveDefaults).toHaveBeenCalledExactlyOnceWith(server, 'claude', value, null, null);
      expect(calls.claudeDefaults).toHaveBeenCalledExactlyOnceWith(server, value);
      expect(check().getAttribute('aria-checked')).toBe('true');
      await act(async () => check().click());
      await settle();
      expect(calls.saveDefaults).toHaveBeenLastCalledWith(server, 'claude', null, null, null);
      expect(calls.claudeDefaults).toHaveBeenCalledOnce();
      expect(check().getAttribute('aria-checked')).toBe('false');
      expect(calls.create).not.toHaveBeenCalled();
    } finally { await act(async () => root.unmount()); }
  });

  it('padrão já gravado igual à escolha abre marcado; falha ao gravar aparece', async () => {
    calls.defaults.mockResolvedValue({ model: 'opus', effort: 'high', permission: '' });
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] });
    calls.saveDefaults.mockRejectedValueOnce(Object.assign(new Error('write-failed'), { status: 500 }));
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      const check = () => button(container, 'native_create_default_for_harness')!;
      expect(check().getAttribute('aria-checked')).toBe('true');
      await act(async () => check().click());
      await settle();
      expect(container.textContent).toContain('default_failed:write-failed');
      expect(check().getAttribute('aria-checked')).toBe('true');
    } finally { await act(async () => root.unmount()); }
  });

  it('padrão com motor vai no escopo do motor e não mexe no settings.json do Claude', async () => {
    calls.engines.mockResolvedValue({ motores: { proxy: { label: 'Proxy', model: 'sol' } } });
    calls.models.mockResolvedValue({ kind: 'engine', reduced: false, models: [{ id: 'sol', name: 'Sol' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      await act(async () => button(container, 'native_claude_provider_picker')!.click());
      await act(async () => button(container, 'Proxy')!.click());
      await settle();
      await act(async () => button(container, 'native_create_default_for_harness')!.click());
      await settle();
      expect(calls.saveDefaults).toHaveBeenCalledWith(server, 'claude', { model: '', effort: '', permission: '' }, 'proxy', null);
      expect(calls.claudeDefaults).not.toHaveBeenCalled();
    } finally { await act(async () => root.unmount()); }
  });

  it('em todas as minhas máquinas espera o padrão marcado e repete a gravação nas outras', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'opus', name: 'Opus' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      await openSettings(container);
      expect(button(container, 'tags_apply_all')).toBeUndefined();
      await openOptions(container);
      await act(async () => button(container, 'tags_apply_all')!.click());
      expect(container.textContent).toContain('tags_apply_needs_default');
      expect(calls.applyDefault).not.toHaveBeenCalled();
      await openSettings(container);
      await act(async () => button(container, 'native_create_default_for_harness')!.click());
      await settle();
      expect(calls.applyDefault).toHaveBeenCalledExactlyOnceWith(calls.target, { provider: 'claude', engine: null, engineAccount: null,
        value: { model: '', effort: '', permission: '' }, mirror: true });
      expect(calls.saveDefaults).toHaveBeenCalledWith(server, 'claude', { model: '', effort: '', permission: '' }, null, null);
      await openOptions(container);
      expect(container.textContent).toContain('Servidor C: tags_apply_ok');
    } finally { await act(async () => root.unmount()); }
  });

  it('descarta esforço padrão incompatível com Haiku', async () => {
    calls.defaults.mockResolvedValue({ model: 'haiku', effort: 'high', permission: '' });
    calls.models.mockResolvedValue({ kind: 'claude', reduced: false, models: [{ id: 'haiku', name: 'Haiku' }] });
    const { container, root } = await renderSheet(false, false);
    await send(container);
    expect(calls.create.mock.calls[0][1].effort).toBeNull();
    root.unmount();
  });

  it('conta e terminal abrem painéis e não aplicam nada à sessão antes de Enviar', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    const { container, root } = await renderSheet(false, false);
    expect(button(container, 'Conta B')).toBeUndefined();
    await pickAccount(container, 'Conta B', false);
    await act(async () => button(container, 'criar_modo_exec: criar_modo_exec_headless')!.click());
    expect(container.querySelector('[data-testid="folder-panel"][aria-label="criar_modo_exec"]')).not.toBeNull();
    await act(async () => button(container, 'criar_modo_exec_tmux')!.click());
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.mutate).not.toHaveBeenCalled();
    expect(calls.models).toHaveBeenLastCalledWith(server, 'claude', null, '/b', null, expect.any(AbortSignal));
    await send(container);
    expect(calls.create).toHaveBeenCalledExactlyOnceWith(server, expect.objectContaining({ config_dir: '/b', headless: false }));
    root.unmount();
  });

  it.each([
    { kind: 'engine', global: true, model: true, visible: true, available: true },
    { kind: 'engine', global: true, model: false, visible: true, available: false },
    { kind: 'engine', global: false, model: true, visible: false, available: false },
    { kind: 'claude', global: true, model: true, visible: false, available: false },
  ])('Fast Claude exige motor e metadata do catálogo: $kind / $global / $model', async ({ kind, global, model, visible, available }) => {
    calls.engines.mockResolvedValue({ motores: { local: { label: 'Motor local', model: 'sol' } } });
    calls.models.mockResolvedValue({ kind, reduced: false, supports_fast: global, models: [{ id: 'sol', name: 'Sol', supports_fast: model }] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'native_claude_provider_picker')!.click());
    await act(async () => button(container, 'Motor local')!.click());
    await closePanel(container, 'composer_session_settings');
    await openSettings(container);
    await act(async () => button(container, 'Sol, Motor local')!.click());
    await openOptions(container);
    const fast = speedRadio(container, 'native_ctl_fast');
    expect(!!fast).toBe(visible);
    if (fast) { expect(fast.disabled).toBe(!available); await act(async () => fast.click()); }
    expect(calls.mutate).not.toHaveBeenCalled();
    await send(container);
    const payload = calls.create.mock.calls[0][1];
    expect(payload.engine).toBe('local');
    if (available) expect(payload.service_tier).toBe('priority');
    else expect(payload).not.toHaveProperty('service_tier');
    root.unmount();
  });

  it.each([
    { tiers: [{ id: 'priority' }, { id: 'ultrafast' }], available: true },
    { tiers: [{ id: 'priority' }, { id: 'ultrafast', hidden: true }], available: false },
    { tiers: [{ id: 'priority' }], available: false },
  ])('Ultra Fast na criação segue o tier do modelo Codex: $tiers', async ({ tiers, available }) => {
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, models: [{ id: 'sol', name: 'Sol', efforts: ['high'], service_tiers: tiers }] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'Sol')!.click());
    await openOptions(container);
    const ultra = speedRadio(container, 'native_ctl_speed_ultrafast')!;
    expect(ultra.disabled).toBe(!available);
    expect(ultra.getAttribute('aria-description') === 'native_ctl_speed_ultrafast_unavailable').toBe(!available);
    await act(async () => ultra.click());
    expect(calls.mutate).not.toHaveBeenCalled();
    await send(container);
    const payload = calls.create.mock.calls[0][1];
    if (available) expect(payload).toMatchObject({ model: 'sol', service_tier: 'ultrafast' });
    else expect(payload).not.toHaveProperty('service_tier');
    root.unmount();
  });

  it.each([true, false])('Ultra Fast Claude consulta e usa a conta vinculada ao motor (%s)', async (ultrafast) => {
    const account = ultrafast ? 'pro' : 'plus';
    const bound = { account, plan: account, email: `${account}@example.test`, label: account, credential_id: `codex:/test/${account}` };
    calls.engines.mockResolvedValue({ motores: { local: { label: 'Motor local', model: 'sol',
      cliproxy_binding: 'linked-account', cliproxy_bound_account: bound, cliproxy_accounts: [bound],
    } } });
    calls.models.mockResolvedValue({ kind: 'engine', reduced: false, supports_fast: true, supports_ultrafast: ultrafast,
      models: [{ id: 'sol', name: 'Sol', supports_fast: true, supports_ultrafast: ultrafast }] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'native_claude_provider_picker')!.click());
    await act(async () => button(container, 'Motor local')!.click());
    await closePanel(container, 'composer_session_settings');
    await openSettings(container);
    await act(async () => button(container, 'Sol, Motor local')!.click());
    await openOptions(container);
    const ultra = speedRadio(container, 'native_ctl_speed_ultrafast')!;
    expect(ultra.disabled).toBe(!ultrafast);
    await act(async () => ultra.click());
    await send(container);
    expect(calls.models.mock.calls.at(-1)?.at(-1)).toBe(account);
    const payload = calls.create.mock.calls[0][1];
    expect(payload.engine_account).toBe(account);
    expect(payload.engine_binding).toBe('linked-account');
    if (ultrafast) expect(payload.service_tier).toBe('ultrafast');
    else expect(payload).not.toHaveProperty('service_tier');
    root.unmount();
  });

  it('conta do CLIProxy que não se leu vira aviso e não impede criar', async () => {
    const bound = { account: 'pro', plan: 'pro', email: 'pro@example.test', label: 'pro', credential_id: 'codex:/test/pro' };
    calls.engines.mockResolvedValue({ motores: { local: { label: 'Motor local', model: 'sol', cliproxy_warning: 'credential-unread',
      cliproxy_binding: 'linked-account', cliproxy_bound_account: bound, cliproxy_accounts: [bound],
    } } });
    calls.models.mockResolvedValue({ kind: 'engine', reduced: false, models: [{ id: 'sol', name: 'Sol' }] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'native_claude_provider_picker')!.click());
    await act(async () => button(container, 'Motor local')!.click());
    expect(container.textContent).toContain('credential-unread');
    await closePanel(container, 'composer_session_settings');
    await send(container);
    expect(calls.create.mock.calls[0][1]).toMatchObject({ engine_account: 'pro' });
    root.unmount();
  });

  it.each(['priority', 'default'])('Fast %s não vaza ao trocar para modelo sem suporte ou outro provider', async (tier) => {
    calls.providers.mockResolvedValue({ codex: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: 'codex', reduced: false, models: [
      { id: 'sol', name: 'Sol', efforts: ['high'], service_tiers: [{ id: 'priority' }] },
      { id: 'mini', name: 'Mini', efforts: ['low'], service_tiers: [] },
    ] });
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'Sol')!.click());
    const fast = () => speedRadio(container, 'native_ctl_fast')!;
    await openOptions(container);
    await act(async () => fast().click());
    if (tier === 'default') await act(async () => speedRadio(container, 'native_ctl_speed_normal')!.click());
    await openSettings(container);
    await act(async () => button(container, 'Mini')!.click());
    await openOptions(container);
    expect(fast().disabled).toBe(true);
    expect(fast().getAttribute('aria-checked')).toBe('false');
    await openSettings(container);
    await act(async () => button(container, 'Claude')!.click());
    await openOptions(container);
    expect(fast()).toBeNull();
    await send(container);
    expect(calls.create.mock.calls[0][1]).not.toHaveProperty('service_tier');
    expect(calls.mutate).not.toHaveBeenCalled();
    root.unmount();
  });

  it.each([
    { provider: 'claude', models: [{ id: 'sonnet', name: 'Sonnet de outra sessão', active: true, context_length: 1000000 }], label: 'config_motores_modelo_padrao', catalogDefault: undefined },
    { provider: 'claude', models: [{ id: 'default', name: 'Default (recommended)', context_length: 200000 }], label: 'criar_padrao · 200K', catalogDefault: undefined },
    { provider: 'claude', models: [{ id: 'opus', name: 'Opus 5.5' }], label: 'config_motores_modelo_padrao', catalogDefault: undefined },
    { provider: 'kimi', models: [{ id: 'kimi-k2', name: 'Kimi K2', context_length: 256000 }], label: 'Kimi K2 · 256K', catalogDefault: 'kimi-k2' },
  ])('sem preferências o chip informa o modelo conhecido ou padrão honestamente: $provider / $models.0.id / $label', async ({ provider, models, label, catalogDefault }) => {
    calls.providers.mockResolvedValue({ [provider]: { disponivel: true, default: true } });
    calls.models.mockResolvedValue({ kind: provider, reduced: false, models, default: catalogDefault });
    const { container, root } = await renderSheet(false, false);
    expect(button(container, 'composer_session_settings')!.getAttribute('aria-valuetext')).toBe(label);
    await send(container);
    expect(calls.create.mock.calls[0][1].model).toBeNull();
    expect(calls.create.mock.calls[0][1]).not.toHaveProperty('service_tier');
    root.unmount();
  });

  it('usa o padrão GPT do servidor e sua conta conectada sem selecionar Claude', async () => {
    calls.providers.mockResolvedValue({
      claude: { disponivel: true, motivo: null, default: false },
      codex: { disponivel: true, motivo: null, default: true },
    });
    calls.accounts.mockResolvedValue([
      { ...defaultAccount, auth: { ...defaultAccount.auth, status: 'disconnected' } }, connected,
    ]);
    const { container, root } = await renderSheet(false, false);
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({
      provider: 'codex', codex_account: 'work', remember_provider: true,
    }));
    root.unmount();
  });

  it('Antigravity com terminal abre na conta Google padrão, com o modelo e sem esforço nem o modo que pergunta', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.defaults.mockResolvedValue({ model: '', effort: '', permission: 'manual' });
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: false, em_uso: false },
      { id: 'trabalho', padrao: false, pasta: '/h/.antigravity-trabalho', credencial: 'antigravity:/h/.antigravity-trabalho',
        logado: true, termos_aceitos: true, em_uso: false },
    ] });
    calls.models.mockResolvedValue({ kind: 'antigravity', reduced: false, models: [{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(calls.models).toHaveBeenLastCalledWith(server, 'antigravity', null, null, 'default', expect.any(AbortSignal));
      expect(container.textContent).toContain('mobile_antigravity_terms_create_hint');
      // O padrão do servidor é sem terminal; com terminal o `manual` salvo não vai.
      await act(async () => button(container, 'criar_modo_exec: criar_modo_exec_headless')!.click());
      await act(async () => button(container, 'criar_modo_exec_tmux')!.click());
      await send(container);
      const body = calls.create.mock.calls[0][1];
      expect(body).toEqual(expect.objectContaining({ provider: 'antigravity', config_dir: null, permission_mode: null, headless: false }));
      expect(body).not.toHaveProperty('effort');
      expect(body).not.toHaveProperty('codex_account');
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity na conta adicional abre sem terminal, com a pasta e o catálogo dela', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: true, em_uso: false },
      { id: 'trabalho', padrao: false, pasta: '/h/.antigravity-trabalho', credencial: 'antigravity:/h/.antigravity-trabalho',
        logado: true, termos_aceitos: false, em_uso: false },
    ] });
    calls.models.mockResolvedValue({ kind: 'antigravity', reduced: false, models: [{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      const trigger = [...container.querySelectorAll<HTMLButtonElement>('button')]
        .find((b) => b.getAttribute('aria-label')?.startsWith('mobile_create_antigravity_account'))!;
      await act(async () => trigger.click());
      await act(async () => button(container, 'trabalho')!.click());
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(calls.models).toHaveBeenLastCalledWith(server, 'antigravity', null, null, 'trabalho', expect.any(AbortSignal));
      expect(container.textContent).toContain('mobile_antigravity_extra_headless_only');
      // Termos só existem na padrão: a adicional não manda aceitá-los.
      expect(container.textContent).not.toContain('mobile_antigravity_terms_create_hint');
      await send(container);
      const body = calls.create.mock.calls[0][1];
      expect(body).toEqual(expect.objectContaining({ provider: 'antigravity', config_dir: '/h/.antigravity-trabalho', headless: true }));
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity com a conta padrão escolhida à mão a leva no pedido, mesmo sem ordem do dono', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: true, em_uso: false },
      { id: 'trabalho', padrao: false, pasta: '/h/.antigravity-trabalho', credencial: 'antigravity:/h/.antigravity-trabalho',
        logado: true, termos_aceitos: true, em_uso: false },
    ] });
    calls.models.mockResolvedValue({ kind: 'antigravity', reduced: false, models: [{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      const choose = async (label: string) => {
        await act(async () => [...container.querySelectorAll<HTMLButtonElement>('button')]
          .find((b) => b.getAttribute('aria-label')?.startsWith('mobile_create_antigravity_account'))!.click());
        await act(async () => button(container, label)!.click());
        for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      };
      await choose('trabalho');
      await choose('mobile_antigravity_default_account');
      await send(container);
      expect(calls.create.mock.calls[0][1]).toEqual(expect.objectContaining({ config_dir: 'default' }));
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity sem escolha segue a ordem do dono só sem terminal, também quando a pessoa troca o modo', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.config.mockResolvedValue({ campos: { headless_default: { valor: false, definido: true, origem: 'app' } }, somente_leitura: {} });
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: true, em_uso: false },
      { id: 'trabalho', padrao: false, pasta: '/h/.antigravity-trabalho', credencial: 'antigravity:/h/.antigravity-trabalho',
        logado: true, termos_aceitos: true, em_uso: false, suggested: true },
    ] });
    calls.models.mockResolvedValue({ kind: 'antigravity', reduced: false, models: [{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(calls.models).toHaveBeenLastCalledWith(server, 'antigravity', null, null, 'default', expect.any(AbortSignal));
      await act(async () => button(container, 'criar_modo_exec: criar_modo_exec_tmux')!.click());
      await act(async () => button(container, 'criar_modo_exec_headless')!.click());
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      await send(container);
      expect(calls.create.mock.calls[0][1]).toEqual(expect.objectContaining({ config_dir: '/h/.antigravity-trabalho', headless: true }));
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity sem terminal, o padrão do servidor, leva o modo que pergunta', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.defaults.mockResolvedValue({ model: '', effort: '', permission: 'manual' });
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: true, em_uso: false },
    ] });
    calls.models.mockResolvedValue({ kind: 'antigravity', reduced: false, models: [{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(button(container, 'criar_modo_exec: criar_modo_exec_headless')).toBeTruthy();
      await send(container);
      const body = calls.create.mock.calls[0][1];
      expect(body).toEqual(expect.objectContaining({ provider: 'antigravity', config_dir: null, permission_mode: 'manual' }));
      expect(body).not.toHaveProperty('headless');
    } finally { act(() => root.unmount()); }
  });

  it('OpenCode abre com o modelo, o esforço dele e o modo padrão gravados, sem conta nem motor', async () => {
    calls.providers.mockResolvedValue({ opencode: { disponivel: true, default: true } });
    calls.defaults.mockResolvedValue({ model: 'openai/gpt-x', effort: 'high', permission: 'manual' });
    calls.models.mockResolvedValue({ kind: 'opencode', reduced: false, default: null,
      models: [{ id: 'openai/gpt-x', name: 'GPT X', efforts: ['low', 'high'] }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(calls.models).toHaveBeenLastCalledWith(server, 'opencode', null, null, null, expect.any(AbortSignal));
      await send(container);
      expect(calls.create.mock.calls[0][1]).toEqual(expect.objectContaining({ provider: 'opencode', model: 'openai/gpt-x', effort: 'high',
        permission_mode: 'manual', config_dir: null, engine: null }));
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity: a conta padrão vai sem pasta, e a conta fora do Google não cria', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: false, termos_aceitos: true, em_uso: false },
    ] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      await send(container);
      expect(calls.create).not.toHaveBeenCalled();
      expect(container.textContent).toContain('mobile_antigravity_sign_in_first');
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity sem escolha mostra o modo que o servidor vai usar', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.defaults.mockResolvedValue(null);
    calls.agyMode = 'bypassPermissions';
    calls.agy.mockResolvedValue({ instalado: true, contas: [
      { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: true, termos_aceitos: true, em_uso: false },
    ] });
    calls.models.mockResolvedValue({ kind: 'antigravity', reduced: false, models: [{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      await openSettings(container);
      expect(button(container, 'criar_permissao')!.getAttribute('aria-valuetext')).toBe('criar_padrao_modo:native_mode_bypassPermissions');
      await send(container);
      expect(calls.create.mock.calls[0][1]).toEqual(expect.objectContaining({ provider: 'antigravity', permission_mode: null }));
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity sem login relê a conta ao voltar ao app e ao entrar pela tela de Contas', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    const signedOut = { id: 'default', padrao: true, pasta: '/h/.gemini', credencial: 'antigravity:/h/.gemini', logado: false, termos_aceitos: true, em_uso: false };
    calls.agy.mockResolvedValue({ instalado: true, contas: [signedOut] });
    calls.models.mockResolvedValue({ kind: 'antigravity', reduced: false, models: [{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }] });
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(container.textContent).toContain('mobile_antigravity_sign_in_first');
      const before = calls.agy.mock.calls.length;
      await act(async () => { for (const listener of calls.appListeners) listener('background'); });
      await act(async () => { for (const listener of calls.appListeners) listener('active'); });
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(calls.agy.mock.calls.length).toBe(before + 1);
      calls.agy.mockResolvedValue({ instalado: true, contas: [{ ...signedOut, logado: true }] });
      await act(async () => announceAntigravitySignedIn('outra-maquina'));
      expect(calls.agy.mock.calls.length).toBe(before + 1);
      await act(async () => announceAntigravitySignedIn(server.id));
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(calls.agy.mock.calls.length).toBe(before + 2);
      expect(container.textContent).not.toContain('mobile_antigravity_sign_in_first');
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'antigravity' }));
    } finally { act(() => root.unmount()); }
  });

  it('Antigravity sem a lista de contas abre na padrão e diz por quê', async () => {
    calls.providers.mockResolvedValue({ antigravity: { disponivel: true, default: true } });
    calls.agy.mockRejectedValue(new Error('agy-list-failed'));
    const { container, root } = await renderSheet(false, false);
    try {
      for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
      expect(container.textContent).toContain('agy-list-failed');
      await send(container);
      expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'antigravity', config_dir: null }));
    } finally { act(() => root.unmount()); }
  });

  it('confirmação manual de Claude não é trocada pela resposta tardia', async () => {
    const pending = deferred<Record<string, unknown>>();
    calls.providers.mockReturnValue(pending.promise);
    const { container, root } = await renderSheet(false, false);
    await openSettings(container);
    await act(async () => button(container, 'Claude')!.click());
    await act(async () => pending.resolve({ codex: { disponivel: true, default: true } }));
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'claude' }));
    root.unmount();
  });

  it('mostra erro da preferência e espera escolha explícita antes de enviar', async () => {
    calls.providers.mockRejectedValue(new Error('provider-probe-failed'));
    const { container, root } = await renderSheet(false, false);
    expect(container.textContent).toContain('provider-probe-failed');
    await send(container);
    expect(calls.create).not.toHaveBeenCalled();
    await openSettings(container);
    await act(async () => button(container, 'Codex')!.click());
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'codex' }));
    root.unmount();
  });

  it('abre os resumos e conserva destino, seleções e texto ao fechar a folha', async () => {
    calls.accounts.mockResolvedValue([defaultAccount, connected]);
    calls.models.mockResolvedValue({ models: [{ id: 'sol', name: 'Sol', efforts: ['low', 'high'] }], reduced: false });
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    await act(async () => type(container, 'primeira mensagem'));
    expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
    calls.scan.mockResolvedValue({ entries: [{ name: 'Child', path: '/repo/child', is_git: true, has_claude_md: false }] });
    await openFolder(container);
    await act(async () => [...container.querySelectorAll('button')].find((button) => button.textContent?.includes('Child'))!.click());
    await flushDismiss();
    await openSettings(container);
    await act(async () => button(container, 'Codex')!.click());
    await closePanel(container, 'composer_session_settings');
    await pickAccount(container, 'Trabalho');
    await openSettings(container);
    await act(async () => button(container, 'Sol')!.click());
    await setReasoning(container, 'reasoning_level_high');
    await closePanel(container, 'composer_session_settings');
    expect(button(container, 'native_new_chat_folder: child')).toBeTruthy();
    expect(button(container, 'composer_session_settings')!.getAttribute('aria-valuetext')).toBe('Sol, high');
    expect((container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement).value).toBe('primeira mensagem');
    await act(async () => button(container, 'nova_conversa_enviar')!.click());
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({
      cwd: '/repo/child', provider: 'codex', codex_account: 'work', model: 'sol', effort: 'high',
    }));
    expect(calls.create).toHaveBeenCalledTimes(1);
    expect(calls.send).toHaveBeenCalledWith(server, 'nova', 'primeira mensagem');
    expect(calls.send).toHaveBeenCalledTimes(1);
    expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
    root.unmount();
  });

  it('autoseleciona a primeira raiz utilizável sem abrir a folha e grava só depois do scan', async () => {
    const roots = deferred<{ name: string; path: string }[]>();
    const scan = deferred<{ entries: [] }>();
    calls.roots.mockReturnValue(roots.promise);
    calls.scan.mockImplementation(async (_server, _root, path) => path === '/missing' ? { entries: [], error: 'not_found' } : scan.promise);
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    await act(async () => type(container, 'primeira mensagem'));
    expect(container.querySelector('[data-folder-panel]')).toBeNull();
    expect(calls.pickerActive).toBe(1);
    // Carregando agora é esqueleto, sem texto: nada escolhível enquanto as raízes não chegam.
    expect(useFolderButton(container)).toBeUndefined();
    expect(button(container, 'Repo')).toBeUndefined();
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
    await act(async () => roots.resolve([{ name: 'Missing', path: '/missing' }, { name: 'Repo', path: '/repo' }]));
    expect(calls.scan).toHaveBeenCalledWith(server, '/missing', '/missing', expect.any(AbortSignal));
    expect(calls.scan).toHaveBeenCalledWith(server, '/repo', '/repo', expect.any(AbortSignal));
    expect(localStorage.getItem('create.project.v1:server-b')).toBeNull();
    await act(async () => scan.resolve({ entries: [] }));
    expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
    expect((container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement).value).toBe('primeira mensagem');
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(false);
    expect(localStorage.getItem('create.project.v1:server-b')).toBe('{"root":"/repo","cwd":"/repo"}');
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    expect(calls.pickerPeak).toBe(1);
    expect(calls.pickerActive).toBe(0);
    root.unmount();
  });

  it.each([
    ['gesto', false], ['controlado', false], ['gesto', true], ['controlado', true],
  ] as const)('fecha por %s com picked=%s sem dois pickers durante callback tardio', async (closing, picked) => {
    if (!picked) calls.roots.mockReturnValue(new Promise(() => {}));
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    await act(async () => type(container, 'texto conservado'));
    expect(calls.pickerActive).toBe(picked ? 0 : 1);
    const initialSignal = calls.roots.mock.calls[0][1] as AbortSignal;
    if (!picked) expect(initialSignal.aborted).toBe(false);
    await openFolder(container);
    const sheet = container.querySelector('[data-folder-panel]')!;
    expect(sheet).toBeTruthy();
    expect(sheet.querySelectorAll('[data-testid="cwd-picker"]').length).toBe(1);
    const sheetSignal = calls.roots.mock.calls.at(-1)![1] as AbortSignal;
    if (sheetSignal) {
      expect(initialSignal.aborted).toBe(true);
      expect(sheetSignal.aborted).toBe(false);
    }
    if (picked) expect(useFolderButton(container)).toBeTruthy();
    await act(async () => button(container, closing === 'gesto' ? 'back-panel' : 'close-panel')!.click());
    expect(calls.dismiss).toBeTruthy();
    expect(container.querySelector('[data-folder-panel]')).toBe(sheet);
    expect(sheet.getAttribute('data-open')).toBe('false');
    expect(calls.pickerActive).toBe(picked ? 0 : 1);
    expect(calls.pickerPeak).toBe(1);
    if (sheetSignal) expect(sheetSignal.aborted).toBe(true);
    expect(sheet.querySelector('[data-testid="cwd-picker"]')).toBeNull();
    expect(useFolderButton(sheet as HTMLElement)).toBeUndefined();
    if (picked) expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
    else expect(container.querySelectorAll('[data-testid="cwd-picker"]').length).toBe(1);
    await flushDismiss();
    expect(container.querySelector('[data-folder-panel]')).toBeNull();
    expect(calls.pickerActive).toBe(picked ? 0 : 1);
    if (sheetSignal) expect(sheetSignal.aborted).toBe(true);
    expect(calls.pickerHistory.every((active) => active <= 1)).toBe(true);
    expect((container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement).value).toBe('texto conservado');
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    root.unmount();
    expect(calls.pickerActive).toBe(0);
    expect(calls.dismiss).toBeNull();
  });

  it.each(['raizes', 'scan', 'preferencia', 'catalogo', 'modelos'] as const)('mantém erro de %s e texto editável no principal fechado sem POST', async (failure) => {
    const message = failure === 'raizes' ? '401: unauthorized'
      : failure === 'scan' ? 'sem_permissao'
      : failure === 'preferencia' ? 'projeto_indisponivel'
      : failure === 'catalogo' ? 'catalogo_recusado' : 'modelos_recusados';
    if (failure === 'raizes') calls.roots.mockRejectedValue(new Error(message));
    if (failure === 'scan') calls.scan.mockResolvedValue({ entries: [], error: 'permission_denied' });
    if (failure === 'preferencia') {
      localStorage.setItem('create.project.v1:server-b', '{"root":"/repo","cwd":"/repo/deleted"}');
      calls.scan.mockResolvedValue({ entries: [], error: 'not_found' });
    }
    if (failure === 'catalogo' || failure === 'modelos') {
      calls.scan.mockReturnValue(new Promise(() => {}));
      if (failure === 'catalogo') calls.configs.mockRejectedValue(new Error(message));
      else calls.models.mockRejectedValue(new Error(message));
    }
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    await act(async () => type(container, 'antes da folha'));
    expect(container.textContent).toContain(message);
    expect(container.querySelector('[data-folder-panel]')).toBeNull();
    await openOptions(container);
    await closePanel(container, 'composer_session_settings');
    await act(async () => type(container, 'depois da folha'));
    expect(container.textContent).toContain(message);
    expect((container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement).value).toBe('depois da folha');
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
    await act(async () => button(container, 'nova_conversa_enviar')!.click());
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    root.unmount();
  });

  it('mantém erro da conta no principal após gesto tardio e bloqueia envio sem apagar texto', async () => {
    calls.accounts.mockRejectedValue(new Error('conta_recusada'));
    const { container, root } = await renderSheet();
    await act(async () => type(container, 'texto da conta'));
    await openOptions(container);
    await closePanel(container, 'composer_session_settings');
    expect(container.textContent).toContain('conta_recusada');
    expect(button(container, 'native_new_chat_folder: repo')).toBeTruthy();
    await act(async () => type(container, 'texto corrigido'));
    expect((container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement).value).toBe('texto corrigido');
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    root.unmount();
  });

  it('confere preferência Windows sem reconstruir o caminho', async () => {
    const path = 'C:\\work\\repo';
    localStorage.setItem('create.project.v1:server-b', JSON.stringify({ root: 'C:\\work', cwd: path }));
    calls.roots.mockResolvedValue([{ name: 'Work', path: 'C:\\work' }]);
    const { container, root } = await renderSheet();
    await openOptions(container);
    expect(container.textContent).toContain(path);
    expect(calls.scan).toHaveBeenCalledWith(server, 'C:\\work', path, expect.any(AbortSignal));
    root.unmount();
  });

  it('valida a subpasta escolhida e restaura ao reabrir', async () => {
    const { container, root } = await renderSheet();
    calls.scan.mockResolvedValue({ entries: [{ name: 'Child', path: '/repo/child', is_git: true, has_claude_md: false }] });
    await openFolder(container);
    await act(async () => [...container.querySelectorAll('button')].find((button) => button.textContent?.includes('Child'))!.click());
    await flushDismiss();
    await openOptions(container);
    expect(container.textContent).toContain('/repo/child');
    expect(localStorage.getItem('create.project.v1:server-b')).toBe('{"root":"/repo","cwd":"/repo/child"}');
    root.unmount();
    const reopened = await renderSheet();
    await openOptions(reopened.container);
    expect(reopened.container.textContent).toContain('/repo/child');
    reopened.root.unmount();
  });

  it('conversa nova: pasta com regra para outra máquina oferece "Abrir na"; com o clique, cria pelo servidor daqui e envia e abre lá', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    const late = deferred<{ serverId: string; text: string } | null>();
    calls.placement.mockReturnValue(late.promise);
    calls.ruleOffer.mockImplementation(async (_s: unknown, _m: unknown, cwd: string) => ({ server: 'vm', serverId: 'server-c', project: 'github.com/a/hangar', cwd }));
    const { container, root } = await renderSheet(false, false);
    try {
      calls.scan.mockResolvedValue({ entries: [{ name: 'Child', path: '/repo/child', is_git: true, has_claude_md: false }] });
      await openFolder(container);
      await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('Child'))!.click());
      await flushDismiss();
      await settle();
      expect(calls.ruleOffer).toHaveBeenLastCalledWith(expect.objectContaining({ id: 'server-b' }), expect.anything(), '/repo/child');
      expect(container.textContent).toContain('native_placement_rule_offer');
      await act(async () => button(container, 'native_placement_rule_open')!.click());
      expect(button(container, 'native_placement_rule_open')).toBeUndefined();
      // A sugestão que chega depois do clique não troca a máquina.
      await act(async () => late.resolve({ serverId: 'server-c', text: 'motivo-fixture' }));
      await send(container);
      expect(calls.create).toHaveBeenCalledTimes(1);
      const [asked, body] = calls.create.mock.calls[0];
      expect(asked).toMatchObject({ id: 'server-b' });
      expect(body).toMatchObject({ cwd: '/repo/child', machine: 'vm' });
      expect(body).not.toHaveProperty('config_dir');
      expect(body).not.toHaveProperty('prewarm');
      expect(calls.send).toHaveBeenCalledWith(calls.target, 'nova', 'oi');
      expect(calls.replace).toHaveBeenCalledWith('/s/server-c/nova');
    } finally { act(() => root.unmount()); }
  });

  it('conversa nova: sem o clique na oferta, cria, envia e abre na máquina desta tela', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    calls.ruleOffer.mockImplementation(async (_s: unknown, _m: unknown, cwd: string) => ({ server: 'vm', serverId: 'server-c', project: 'github.com/a/hangar', cwd }));
    const { container, root } = await renderSheet(false, false);
    try {
      calls.scan.mockResolvedValue({ entries: [{ name: 'Child', path: '/repo/child', is_git: true, has_claude_md: false }] });
      await openFolder(container);
      await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('Child'))!.click());
      await flushDismiss();
      await settle();
      expect(container.textContent).toContain('native_placement_rule_offer');
      await send(container);
      expect(calls.create.mock.calls[0]?.[0]).toMatchObject({ id: 'server-b' });
      expect(calls.create.mock.calls[0]?.[1]).not.toHaveProperty('machine');
      expect(calls.send).toHaveBeenCalledWith(server, 'nova', 'oi');
      expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
    } finally { act(() => root.unmount()); }
  });

  it('conversa nova: a carga da pasta já marca a outra máquina, sem clique, e cria lá pelo servidor daqui', async () => {
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    calls.ruleOffer.mockImplementation(async (_s: unknown, _m: unknown, cwd: string) =>
      ({ server: 'vm', serverId: 'server-c', project: null, text: 'motivo-carga', cwd, mark: true }));
    const { container, root } = await renderSheet(false, false);
    try {
      calls.scan.mockResolvedValue({ entries: [{ name: 'Child', path: '/repo/child', is_git: true, has_claude_md: false }] });
      await openFolder(container);
      await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('Child'))!.click());
      await flushDismiss();
      await settle();
      expect(container.textContent).toContain('native_new_chat_machine_suggested');
      expect(button(container, 'native_placement_rule_open')).toBeUndefined();
      await send(container);
      const [asked, body] = calls.create.mock.calls[0];
      expect(asked).toMatchObject({ id: 'server-b' });
      expect(body).toMatchObject({ cwd: '/repo/child', machine: 'vm' });
      expect(calls.replace).toHaveBeenCalledWith('/s/server-c/nova');
    } finally { act(() => root.unmount()); }
  });

  it('cria Claude no destino explícito do projeto', async () => {
    const { container, root } = await renderSheet();
    await openSettings(container);
    await act(async () => button(container, 'Claude')!.click());
    await openOptions(container);
    await act(async () => {
      const field = container.querySelector('textarea[aria-label="comum_nome"]') as HTMLTextAreaElement;
      field.value = 'meu-nome';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'claude', cwd: '/repo', name: 'meu-nome' }));
    expect(calls.send).toHaveBeenCalledWith(server, 'nova', 'oi');
    expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
    root.unmount();
  });

  it.each([
    ['sem escolha, a conta ativa não vai (D-003: o servidor decide)', null, null, null],
    ['a conta ativa escolhida à mão vai', null, 'Conta A', '/a'],
    ['a conta lembrada no aparelho não vai: a seleção abre na ativa do servidor', '/b', null, null],
  ])('%s', async (_case, remembered, pick, expected) => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    if (remembered) localStorage.setItem(`create.choices.v1:${server.id}`, JSON.stringify({ configDir: remembered }));
    const { container, root } = await renderSheet(false, false);
    if (pick) await pickAccount(container, pick, false);
    await send(container);
    expect(calls.create.mock.calls.at(-1)?.[1]).toMatchObject({ provider: 'claude' });
    expect(calls.create.mock.calls.at(-1)?.[1]?.config_dir).toBe(expected);
    root.unmount();
  });

  it('a conta trocada pela cota esgotada vai no pedido', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    calls.cotas = [
      { id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '7d', pct: 100 }] },
      { id: 'claude:/b', estado: 'lida', janelas: [{ rotulo: '5h', pct: 10 }] },
    ];
    const { container, root } = await renderSheet(false, false);
    await send(container);
    expect(calls.create.mock.calls.at(-1)?.[1]?.config_dir).toBe('/b');
    expect(calls.create.mock.calls.at(-1)?.[1]?.force_account).toBeUndefined();
    root.unmount();
  });

  it('a conta trocada pela cota pode abrir mesmo assim, e desfazer volta para a de mais folga', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    calls.cotas = [
      { id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '5h', pct: 2 }, { rotulo: '7d', pct: 96 }] },
      { id: 'claude:/b', estado: 'lida', janelas: [{ rotulo: '7d', pct: 48 }] },
    ];
    const { container, root } = await renderSheet(false, false);
    expect(container.textContent).toContain('force_note:Conta A:96:na_semana:Conta B');
    await act(async () => button(container, 'force_action:Conta A')!.click());
    expect(container.textContent).toContain('forced_note:Conta A:96:na_semana');
    await act(async () => button(container, 'comum_desfazer')!.click());
    expect(container.textContent).toContain('force_note:Conta A:96:na_semana:Conta B');
    await act(async () => button(container, 'force_action:Conta A')!.click());
    await send(container);
    expect(calls.create.mock.calls.at(-1)?.[1]).toMatchObject({ config_dir: '/a', force_account: true });
    root.unmount();
  });

  it('a linha mostra a janela que decidiu a troca, mesmo a de um modelo', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    calls.cotas = [
      { id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '5h', pct: 20 }, { rotulo: '7d opus', pct: 97, por_modelo: true }] },
      { id: 'claude:/b', estado: 'lida', janelas: [{ rotulo: '7d', pct: 40 }] },
    ];
    const { container, root } = await renderSheet(false, false);
    expect(container.textContent).toContain('force_note:Conta A:97:na_janela:7d opus:Conta B');
    root.unmount();
  });

  it('a conta esgotada escolhida à mão vai para a de mais folga, com a opção de abrir nela', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    calls.cotas = [
      { id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '7d', pct: 40 }] },
      { id: 'claude:/b', estado: 'lida', janelas: [{ rotulo: '5h', pct: 97 }] },
    ];
    const { container, root } = await renderSheet(false, false);
    expect(container.textContent).not.toContain('force_note');
    await pickAccount(container, 'Conta B', false);
    expect(container.textContent).toContain('force_note:Conta B:97:nas_5h:Conta A');
    await act(async () => button(container, 'force_action:Conta B')!.click());
    await send(container);
    expect(calls.create.mock.calls.at(-1)?.[1]).toMatchObject({ config_dir: '/b', force_account: true });
    root.unmount();
  });

  it('sem escolha, abre na conta que o servidor sugere e a manda no pedido', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    calls.suggestion = { path: '/b' };
    const { container, root } = await renderSheet(false, false);
    await send(container);
    expect(calls.create.mock.calls.at(-1)?.[1]?.config_dir).toBe('/b');
    root.unmount();
  });

  it('a sugestão não passa por cima da conta escolhida à mão', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    calls.suggestion = { path: '/b' };
    const { container, root } = await renderSheet(false, false);
    await pickAccount(container, 'Conta A', false);
    await send(container);
    expect(calls.create.mock.calls.at(-1)?.[1]?.config_dir).toBe('/a');
    root.unmount();
  });

  it('trocar a pasta pede nova reserva só depois de 600 ms parado; desmontar libera', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    calls.prewarm.mockResolvedValue({ id: 'k1', fingerprint: 'f', name: 'repo' });
    const { container, root } = await renderSheet(false, false);
    await act(async () => { await vi.advanceTimersByTimeAsync(600); });
    expect(calls.prewarm).toHaveBeenCalledTimes(1);
    expect(calls.prewarm).toHaveBeenLastCalledWith(server, expect.objectContaining({ provider: 'claude', headless: true }), expect.any(String));
    const clientId = calls.prewarm.mock.calls[0][2];
    calls.scan.mockResolvedValue({ entries: [{ name: 'Child', path: '/repo/child', is_git: true, has_claude_md: false }] });
    await openFolder(container);
    await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('Child'))!.click());
    await flushDismiss();
    await act(async () => { await vi.advanceTimersByTimeAsync(599); });
    expect(calls.prewarm).toHaveBeenCalledTimes(1);
    await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    expect(calls.prewarm).toHaveBeenCalledTimes(2);
    expect(calls.prewarm).toHaveBeenLastCalledWith(server, expect.objectContaining({ cwd: '/repo/child' }), clientId);
    act(() => root.unmount());
    expect(calls.releasePrewarm).toHaveBeenCalledWith(server, 'k1', clientId);
  });

  it('o create leva o prewarm e o nome da reserva, com a renovação parada antes', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    calls.prewarm.mockResolvedValue({ id: 'k1', fingerprint: 'f', name: 'reserva' });
    const { container, root } = await renderSheet(false, false);
    await act(async () => { await vi.advanceTimersByTimeAsync(600); });
    await send(container);
    expect(calls.create).toHaveBeenLastCalledWith(server, expect.objectContaining({ prewarm: 'k1', name: 'reserva' }));
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
    expect(calls.prewarm).toHaveBeenCalledTimes(1);
    // A reserva virou a sessão: sair da tela não a solta.
    act(() => root.unmount());
    expect(calls.releasePrewarm).not.toHaveBeenCalled();
  });

  it('app em segundo plano solta a reserva; de volta à frente, pede outra', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    calls.prewarm.mockResolvedValue({ id: 'k1', fingerprint: 'f', name: 'repo' });
    const { root } = await renderSheet(false, false);
    await act(async () => { await vi.advanceTimersByTimeAsync(600); });
    await appState('background');
    expect(calls.releasePrewarm).toHaveBeenCalledWith(server, 'k1', expect.any(String));
    await appState('active');
    await act(async () => { await vi.advanceTimersByTimeAsync(600); });
    expect(calls.prewarm).toHaveBeenCalledTimes(2);
    act(() => root.unmount());
  });

  it('Codex não pede reserva', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const { root } = await renderSheet();
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(calls.prewarm).not.toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('diz por que a cota da conta não atualizou ao lado dos números antigos', async () => {
    calls.configs.mockResolvedValue([{ path: '/a', label: 'Conta A', active: true }, { path: '/b', label: 'Conta B', active: false }]);
    const antiga: CotaContaResumo = { id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '5h', pct: 42 }], motivo: 'sem-resposta' };
    calls.cotas = [antiga];
    const { container, root } = await renderSheet(false, false);
    await openOptions(container);
    expect(motivoCotaAntiga(antiga)).toBeTruthy();
    expect(container.textContent).toContain(`5h 42% · ${motivoCotaAntiga(antiga)}`);
    root.unmount();
  });

  it('mostra preferência indisponível sem substituir a pasta', async () => {
    localStorage.setItem('create.project.v1:server-b', '{"root":"/repo","cwd":"/repo/deleted"}');
    calls.scan.mockResolvedValue({ entries: [], error: 'not_found' });
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    expect(container.textContent).toContain('projeto_indisponivel');
    expect(container.textContent).toContain('native_create_computer_folder');
    expect(calls.create).not.toHaveBeenCalled();
    expect(calls.save).not.toHaveBeenCalled();
    root.unmount();
  });

  it('preserva erro de autenticação legível no seletor', async () => {
    calls.roots.mockRejectedValue(new Error('401: unauthorized'));
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    expect(container.textContent).toContain('401: unauthorized');
    expect(container.textContent).toContain('native_create_computer_folder');
    root.unmount();
  });

  it('descarta scan, contas Claude e modelos tardios ao mudar de máquina', async () => {
    const scan = deferred<{ entries: [] }>(); const models = deferred<{ models: { id: string; name: string }[]; reduced: boolean }>();
    const configs = deferred<{ path: string; label: string; active: boolean }[]>();
    calls.configs.mockReturnValueOnce(configs.promise);
    calls.scan.mockReturnValueOnce(scan.promise); calls.models.mockReturnValueOnce(models.promise);
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
    calls.roots.mockResolvedValue([{ name: 'Other', path: '/other' }]);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    await act(async () => button(container, 'native_new_chat_machine: Servidor B')!.click());
    await act(async () => button(container, 'Servidor C')!.click());
    await openOptions(container);
    await act(async () => { scan.resolve({ entries: [] }); configs.resolve([{ path: '/old', label: 'Conta antiga', active: true }]); models.resolve({ models: [{ id: 'old', name: 'Modelo antigo' }], reduced: false }); });
    expect(container.textContent).toContain('/other');
    expect(container.textContent).not.toContain('/repo');
    expect(container.textContent).not.toContain('Modelo antigo');
    expect(calls.models).not.toHaveBeenCalledWith(calls.target, 'claude', null, '/old', null, expect.any(AbortSignal));
    expect(localStorage.getItem('create.project.v1:server-b')).toBeNull();
    root.unmount();
  });

  it('informa falha ao salvar preferência sem impedir seleção válida', async () => {
    calls.save.mockImplementation(() => { throw new Error('storage failed'); });
    const { container, root } = await renderSheet();
    expect(container.textContent).toContain('projeto_salvar_erro');
    await openOptions(container);
    expect(container.textContent).toContain('/repo');
    root.unmount();
  });

  it('seleciona conta do servidor e envia a conta no create', async () => {
    const { container, root } = await renderSheet();
    await act(async () => Promise.resolve());
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'codex', codex_account: 'work' }));
    root.unmount();
  });

  it('abre a sessão sem esperar a sincronização da conta na tela', async () => {
    calls.prepare.mockReturnValue(new Promise(() => {}));
    const { container, root } = await renderSheet();
    await send(container);
    expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
    root.unmount();
  });

  it('Conferir mostra só as três últimas mensagens do usuário sem repetir criação ou envio', async () => {
    calls.send.mockRejectedValueOnce(new TypeError('offline'));
    calls.history.mockResolvedValue([
      { kind: 'user_msg', id: 'u1', text: 'mensagem mais antiga' },
      { kind: 'user_msg', id: 'u2', text: 'primeira recebida' },
      { kind: 'assistant_msg', id: 'a1', text: 'resposta do assistente' },
      { kind: 'user_msg', id: 'u3', text: 'segunda recebida' },
      { kind: 'user_msg', id: 'u4', text: 'terceira recebida' },
    ]);
    const { container, root } = await renderSheet();
    await send(container);
    expect(container.textContent).not.toContain('new_conversation_received_messages');
    await act(async () => button(container, 'nova_conversa_conferir')!.click());
    expect(container.textContent).toContain('new_conversation_received_messages');
    expect(container.textContent).toContain('primeira recebida');
    expect(container.textContent).toContain('segunda recebida');
    expect(container.textContent).toContain('terceira recebida');
    expect(container.textContent).not.toContain('mensagem mais antiga');
    expect(container.textContent).not.toContain('resposta do assistente');
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
    expect(calls.create).toHaveBeenCalledOnce();
    expect(calls.send).toHaveBeenCalledOnce();
    root.unmount();
  });

  // Cada linha da tabela é a lista de argumentos: o histórico vai embrulhado num array a mais.
  it.each([[[]], [[{ kind: 'assistant_msg', id: 'a1', text: 'só resposta' }]]])(
    'Conferir sem user_msg mostra vazio; falha posterior continua visível (%j)', async (events) => {
      calls.send.mockRejectedValueOnce(new TypeError('offline'));
      calls.history.mockResolvedValueOnce(events).mockRejectedValueOnce(new Error('consulta indisponível'));
      const { container, root } = await renderSheet();
      await send(container);
      await act(async () => button(container, 'nova_conversa_conferir')!.click());
      expect(container.textContent).toContain('new_conversation_no_received_messages');
      expect(container.textContent).not.toContain('só resposta');
      await act(async () => button(container, 'nova_conversa_conferir')!.click());
      expect(container.textContent).toContain('nova_conversa_envio_conferir_erro:consulta indisponível');
      expect(container.textContent).not.toContain('new_conversation_no_received_messages');
      expect(calls.create).toHaveBeenCalledOnce();
      expect(calls.send).toHaveBeenCalledOnce();
      root.unmount();
    },
  );

  it('cria normalmente sob StrictMode após o ciclo de efeitos', async () => {
    const { container, root } = await renderSheet(true);
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ provider: 'codex', codex_account: 'work' }));
    expect(calls.replace).toHaveBeenCalled();
    root.unmount();
  });

  it('envia esforço Codex do modelo escolhido e limpa esforço incompatível', async () => {
    calls.models.mockResolvedValue({ models: [
      { id: 'sol', name: 'Sol', efforts: ['low', 'high'] },
      { id: 'mini', name: 'Mini', efforts: ['low'] },
    ], reduced: false });
    const { container, root } = await renderSheet();
    await openSettings(container);
    await act(async () => button(container, 'Sol')!.click());
    await setReasoning(container, 'reasoning_level_high');
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ model: 'sol', effort: 'high', codex_account: 'work' }));
    calls.create.mockClear();
    await act(async () => button(container, 'nova_conversa_descartar')!.click());
    await openSettings(container);
    await act(async () => button(container, 'Mini')!.click());
    await send(container);
    expect(calls.create).toHaveBeenCalledWith(server, expect.objectContaining({ model: 'mini', effort: null, codex_account: 'work' }));
    root.unmount();
  });

  it('retoma conversa Codex com a identidade do ArchiveEntry', async () => {
    calls.archives.mockResolvedValue([archived]);
    const { container, root } = await renderSheet();
    await act(async () => Promise.resolve());
    await openOptions(container);
    await act(async () => button(container, 'criar_retomar_escolha')!.click());
    expect(container.textContent).toContain('última mensagem');
    const option = [...container.querySelectorAll('button')].find((button) => button.textContent === 'última mensagem');
    expect(option).toBeTruthy();
    await act(async () => option!.click());
    const resume = [...container.querySelectorAll('button')].find((button) => button.textContent === 'criar_retomar_acao');
    expect(resume).toBeTruthy();
    await act(async () => resume!.click());
    expect(calls.resume).toHaveBeenCalledWith('-repo', 'sid-1', null, null, 'codex', 'work', server);
    expect(calls.prepare).not.toHaveBeenCalled();
    expect(calls.create).not.toHaveBeenCalled();
    root.unmount();
  });

  it('não navega se desmontar depois que o create fica pendente', async () => {
    const pending = deferred<{ name: string; state: 'idle' }>();
    calls.create.mockReturnValue(pending.promise);
    const { container, root } = await renderSheet();
    await send(container);
    root.unmount();
    await act(async () => pending.resolve({ name: 'nova', state: 'idle' }));
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
    expect(calls.replace).not.toHaveBeenCalled();
    expect(calls.send).toHaveBeenCalledWith(server, 'nova', 'oi');
  });

  it('libera a retomada ao trocar de conta e descarta a operação antiga', async () => {
    calls.accounts.mockResolvedValue([connected, defaultAccount]);
    calls.archives.mockResolvedValue([archived]);
    const pending = deferred<{ name: string; state: 'idle' }>();
    calls.resume.mockReturnValue(pending.promise);
    const { container, root } = await renderSheet();
    await pickAccount(container, 'Trabalho');
    await act(async () => Promise.resolve());
    await act(async () => button(container, 'criar_retomar')!.click());
    await act(async () => button(container, 'última mensagem')!.click());
    expect(calls.resume).toHaveBeenCalledOnce();
    await pickAccount(container, 'Padrão');
    await act(async () => type(container, 'oi'));
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(false);
    await act(async () => pending.resolve({ name: 'retomada', state: 'idle' }));
    expect(calls.replace).not.toHaveBeenCalled();
    root.unmount();
  });

  it('não navega se desmontar enquanto a retomada está pendente', async () => {
    calls.archives.mockResolvedValue([archived]);
    const pending = deferred<{ name: string; state: 'idle' }>();
    calls.resume.mockReturnValue(pending.promise);
    const { container, root } = await renderSheet();
    expect(button(container, 'última mensagem')).toBeUndefined();
    await act(async () => button(container, 'criar_retomar')!.click());
    await act(async () => button(container, 'última mensagem')!.click());
    expect(calls.resume).toHaveBeenCalledOnce();
    root.unmount();
    await act(async () => pending.resolve({ name: 'retomada', state: 'idle' }));
    expect(calls.replace).not.toHaveBeenCalled();
  });
  it('mostra o campo e aceita texto enquanto as raízes carregam, sem enviar sem destino', async () => {
    calls.roots.mockReturnValue(new Promise(() => {}));
    const container = document.createElement('div'); const root = createRoot(container);
    await act(async () => root.render(createElement(CreateSessionSheet)));
    await act(async () => type(container, 'primeira'));
    expect((container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement).value).toBe('primeira');
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
    expect(container.textContent).toContain('nova_conversa_sem_destino');
    expect(container.textContent).toContain('Servidor B');
    root.unmount();
  });

  it('reabre tentativa gravada em criação como incerta, sem novo POST', async () => {
    localStorage.setItem('create.attempt.v1:server-b', JSON.stringify({
      id: 'a1', serverId: 'server-b', text: 'guardada', phase: 'creating', sessionName: null,
      body: { name: 'repo-a1', cwd: '/repo', provider: 'claude' },
    }));
    const { container, root } = await renderSheet();
    expect(container.textContent).toContain('nova_conversa_guardada');
    expect(container.textContent).toContain('nova_conversa_criacao_incerta');
    expect(button(container, 'nova_conversa_conferir')).toBeTruthy();
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
    expect(calls.create).not.toHaveBeenCalled();
    root.unmount();
  });

  it('mensagem já entregue não volta ao campo ao reabrir, nem depois de descartar', async () => {
    localStorage.setItem('create.attempt.v1:server-b', JSON.stringify({
      id: 'a2', serverId: 'server-b', text: 'entregue', phase: 'sent', sessionName: 'nova',
      body: { name: 'repo-a2', cwd: '/repo', provider: 'claude' },
    }));
    const { container, root } = await renderSheet();
    const input = container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement;
    expect(input.value).toBe('');
    expect(container.textContent).toContain('nova_conversa_guardada');
    expect(button(container, 'nova_conversa_abrir')).toBeTruthy();
    await act(async () => button(container, 'nova_conversa_descartar')!.click());
    expect(input.value).toBe('');
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(true);
    expect(calls.create).not.toHaveBeenCalled();
    root.unmount();
  });

  it('toque duplo em Enviar dispara um único create', async () => {
    const pending = deferred<{ name: string; state: 'idle' }>();
    calls.create.mockReturnValue(pending.promise);
    const { container, root } = await renderSheet();
    await act(async () => type(container, 'oi'));
    const enviar = button(container, 'nova_conversa_enviar')!;
    await act(async () => { enviar.click(); enviar.click(); });
    await act(async () => pending.resolve({ name: 'nova', state: 'idle' }));
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
    expect(calls.create).toHaveBeenCalledTimes(1);
    expect(calls.send).toHaveBeenCalledTimes(1);
    root.unmount();
  });

  it('cwd recusado mantém o texto editável com o motivo e não navega', async () => {
    calls.create.mockRejectedValueOnce(Object.assign(new Error('400: diretório não existe'), { status: 400 }));
    const { container, root } = await renderSheet();
    await send(container);
    const input = container.querySelector('textarea[aria-label="nova_conversa_placeholder"]') as HTMLTextAreaElement;
    expect(input.value).toBe('oi');
    expect(container.textContent).toContain('400: diretório não existe');
    expect(button(container, 'nova_conversa_enviar')!.disabled).toBe(false);
    expect(calls.replace).not.toHaveBeenCalled();
    expect(calls.send).not.toHaveBeenCalled();
    root.unmount();
  });

  it('create OK e input recusado abre a mesma sessão e não cria de novo', async () => {
    calls.send.mockRejectedValueOnce(Object.assign(new Error('recusado'), { status: 400 }));
    const { container, root } = await renderSheet();
    await send(container);
    expect(calls.create).toHaveBeenCalledTimes(1);
    expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
    await act(async () => button(container, 'nova_conversa_reenviar')!.click());
    for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
    expect(calls.create).toHaveBeenCalledTimes(1);
    expect(calls.send).toHaveBeenCalledTimes(2);
    expect(calls.send).toHaveBeenLastCalledWith(server, 'nova', 'oi');
    root.unmount();
  });
  describe('formulário completo', () => {
    const folder = { name: 'hangar', path: '/repo/hangar', is_git: true, has_claude_md: true, mtime: 10 };
    async function renderForm(onClose = vi.fn()) {
      const container = document.createElement('div');
      const root = createRoot(container);
      await act(async () => root.render(createElement(CreateSessionSheet, { layout: 'form', onClose })));
      await act(async () => Promise.resolve());
      return { container, root, onClose };
    }
    async function pickFolder(container: HTMLElement) {
      await act(async () => button(container, 'native_new_chat_folder: criar_escolher_pasta')!.click());
      await act(async () => Promise.resolve());
      await act(async () => button(container, 'hangar')!.click());
      await act(async () => Promise.resolve());
    }

    it('recolhe o teclado ao abrir o menu Máquina', async () => {
      const { container, root } = await renderForm();
      const dismissKeyboard = vi.spyOn(Keyboard, 'dismiss');
      try {
        await act(async () => button(container, 'native_new_chat_machine: Servidor B')!.click());
        expect(dismissKeyboard).toHaveBeenCalledOnce();
        expect(button(container, 'Servidor B')).toBeDefined();
      } finally {
        dismissKeyboard.mockRestore();
        act(() => root.unmount());
      }
    });

    it('mostra as escolhas como linhas e Criar abre a sessão nova com o que foi escolhido', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      const { container, root } = await renderForm();
      try {
        expect(button(container, 'native_new_chat_machine: Servidor B')).toBeDefined();
        expect(button(container, 'Claude')?.getAttribute('aria-checked')).toBe('true');
        await pickFolder(container);
        expect(button(container, 'native_new_chat_folder: hangar')).toBeDefined();
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.create).toHaveBeenCalledTimes(1);
        const body = calls.create.mock.calls[0][1];
        expect(body).toMatchObject({ cwd: '/repo/hangar', provider: 'claude' });
        expect(body.name).toBe('hangar');
        expect(calls.send).not.toHaveBeenCalled();
        expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
      } finally { act(() => root.unmount()); }
    });

    it('OpenCode: a linha do modelo abre a lista por provedor e a escolha vai na criação', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.providers.mockResolvedValue({ opencode: { disponivel: true, default: true } });
      calls.models.mockResolvedValue({ kind: 'opencode', reduced: false, default: null,
        models: [{ id: 'kimi/k3', name: 'Kimi K3', efforts: [], provider_name: 'Kimi' }] });
      const { container, root } = await renderForm();
      try {
        for (let i = 0; i < 4; i++) await act(async () => Promise.resolve());
        await pickFolder(container);
        await act(async () => container.querySelector<HTMLButtonElement>('[aria-label^="composer_modelo: "]')!.click());
        await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Kimi K3, Kimi"]')!.click());
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.create.mock.calls[0][1]).toMatchObject({ provider: 'opencode', model: 'kimi/k3' });
      } finally { act(() => root.unmount()); }
    });

    it('pasta com regra para outra máquina: sem clique fica aqui; com "Abrir na", o servidor daqui encaminha para lá', async () => {
      calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.ruleOffer.mockResolvedValue({ server: 'vm', serverId: 'server-c', project: 'github.com/a/hangar', cwd: '/repo/hangar' });
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        expect(calls.ruleOffer).toHaveBeenCalledWith(expect.objectContaining({ id: 'server-b' }), expect.anything(), '/repo/hangar');
        expect(container.textContent).toContain('native_placement_rule_offer');
        expect(button(container, 'native_new_chat_machine: Servidor B')).toBeTruthy();
        await act(async () => button(container, 'native_placement_rule_open')!.click());
        expect(button(container, 'native_new_chat_machine: Servidor C')).toBeTruthy();
        await act(async () => button(container, 'criar_criar')!.click());
        await settle();
        expect(calls.create).toHaveBeenCalledTimes(1);
        const [asked, body] = calls.create.mock.calls[0];
        // O pedido vai ao servidor desta tela, com a máquina da regra e sem a conta daqui.
        expect(asked).toMatchObject({ id: 'server-b' });
        expect(body).toMatchObject({ cwd: '/repo/hangar', machine: 'vm' });
        expect(body).not.toHaveProperty('config_dir');
        expect(calls.replace).toHaveBeenCalledWith('/s/server-c/nova');
      } finally { act(() => root.unmount()); }
    });

    it('sem o clique na oferta, a sessão nasce na máquina desta tela', async () => {
      calls.target = { id: 'server-c', label: 'Servidor C', baseUrl: 'https://c.local', token: 'token-c' };
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.ruleOffer.mockResolvedValue({ server: 'vm', serverId: 'server-c', project: 'github.com/a/hangar', cwd: '/repo/hangar' });
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => button(container, 'criar_criar')!.click());
        await settle();
        expect(calls.create.mock.calls[0]?.[1]).not.toHaveProperty('machine');
        expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
      } finally { act(() => root.unmount()); }
    });

    it('o agente é escolhido no controle segmentado com todos à vista e o motivo do apagado embaixo', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.providers.mockResolvedValue({ claude: { disponivel: true, default: true }, antigravity: { disponivel: false, motivo: 'sem_permissao' } });
      const { container, root } = await renderForm();
      try {
        const track = container.querySelector<HTMLElement>('[role="radiogroup"][aria-label="native_create_provider_aria"]')!;
        expect([...track.querySelectorAll('button')].map((b) => b.getAttribute('aria-label')))
          .toEqual(['Claude', 'Codex', 'Pi', 'Kimi', 'OMP', 'Antigravity', 'OpenCode']);
        expect(button(track, 'Antigravity')!.disabled).toBe(true);
        expect(container.textContent).toContain('native_create_provider_execution_denied:Antigravity');
        await act(async () => button(track, 'Kimi')!.click());
        await settle();
        expect(button(track, 'Kimi')!.getAttribute('aria-checked')).toBe('true');
        expect(button(track, 'Claude')!.getAttribute('aria-checked')).toBe('false');
        await pickFolder(container);
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.create.mock.calls[0][1]).toMatchObject({ provider: 'kimi' });
      } finally { act(() => root.unmount()); }
    });

    it('sem nome digitado, a sessão segue a pasta como no servidor: a pasta já em uso vira pasta-2', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.sessions.mockResolvedValue([{ name: 'hangar', cwd: '/repo/hangar' }]);
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.create.mock.calls[0][1].name).toBe('hangar-2');
      } finally { act(() => root.unmount()); }
    });

    it('nome automático que o servidor diz em uso tenta uma vez com o próximo, sem abrir a sessão antiga', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.create.mockRejectedValueOnce(Object.assign(new Error('nome em uso'), { status: 409, code: 'erro_nome_em_uso' }));
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => button(container, 'criar_criar')!.click());
        for (let i = 0; i < 5; i++) await act(async () => Promise.resolve());
        expect(calls.create.mock.calls.map((call) => call[1].name)).toEqual(['hangar', 'hangar-2']);
        expect(calls.replace).toHaveBeenCalledWith('/s/server-b/nova');
      } finally { act(() => root.unmount()); }
    });

    it('nome da reserva em uso: o próximo automático vai sem o prewarm', async () => {
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.prewarm.mockResolvedValue({ id: 'k1', fingerprint: 'f', name: 'reserva' });
      calls.create.mockRejectedValueOnce(Object.assign(new Error('nome em uso'), { status: 409, code: 'erro_nome_em_uso' }));
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => { await vi.advanceTimersByTimeAsync(600); });
        expect(calls.prewarm).toHaveBeenCalledTimes(1);
        await act(async () => button(container, 'criar_criar')!.click());
        for (let i = 0; i < 5; i++) await act(async () => Promise.resolve());
        expect(calls.create.mock.calls.map((call) => [call[1].name, call[1].prewarm])).toEqual([['reserva', 'k1'], ['hangar', undefined]]);
      } finally { act(() => root.unmount()); }
    });

    it('Criar fica desligado sem pasta', async () => {
      const { container, root } = await renderForm();
      try {
        const create = button(container, 'criar_criar')!;
        expect(create.getAttribute('aria-disabled') === 'true' || create.hasAttribute('disabled')).toBe(true);
        await act(async () => create.click());
        expect(calls.create).not.toHaveBeenCalled();
      } finally { act(() => root.unmount()); }
    });

    it('falha ao criar aparece na tela e não navega', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.create.mockRejectedValue(new Error('nome em uso'));
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect([...container.querySelectorAll('[role="alert"]')].map((n) => n.textContent)).toContain('nome em uso');
        expect(calls.replace).not.toHaveBeenCalled();
      } finally { act(() => root.unmount()); }
    });

    it('na tela de pasta as worktrees ficam dentro do repositório; mescladas só ao pedir', async () => {
      const wt = (name: string, extra: object) => ({ path: `/repo/${name}`, repo: '/repo/hangar', exists: true, branch: `b/${name}`, base: 'main',
        main_branch: 'main', merged: true, ahead: 0, dirty: 0, ignored: [], sessions: [], closed: 0, ...extra });
      calls.scan.mockResolvedValue({ entries: [folder, { ...folder, name: 'hangar-menu', path: '/repo/hangar-menu', mtime: 20 },
        { ...folder, name: 'hangar-anim', path: '/repo/hangar-anim', mtime: 5 }] });
      calls.worktrees.mockResolvedValue([{ repo: '/repo/hangar', worktrees: [wt('hangar-menu', { sessions: ['mobile-menu'], merged: false }), wt('hangar-anim', {})] }]);
      const { container, root } = await renderForm();
      try {
        await act(async () => button(container, 'native_new_chat_folder: criar_escolher_pasta')!.click());
        await act(async () => Promise.resolve());
        expect(button(container, 'hangar')).toBeDefined();
        expect(button(container, 'hangar-menu')).toBeUndefined();
        await act(async () => button(container, 'hangar: native_create_worktrees')!.click());
        expect(button(container, 'hangar-menu')).toBeDefined();
        expect(button(container, 'hangar-anim')).toBeUndefined();
        await act(async () => button(container, 'native_create_worktrees_merged')!.click());
        await act(async () => button(container, 'hangar-anim')!.click());
        await act(async () => Promise.resolve());
        expect(button(container, 'native_new_chat_folder: hangar-anim')).toBeDefined();
      } finally { act(() => root.unmount()); }
    });

    it('escolher uma worktree que já existe no painel de branch cria a sessão na pasta dela, sem branch', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.worktrees.mockResolvedValue([{ repo: '/repo/hangar', worktrees: [{ path: '/repo/hangar-menu', repo: '/repo/hangar', exists: true,
        branch: 'b/menu', base: 'main', main_branch: 'main', merged: false, ahead: 0, dirty: 0, ignored: [], sessions: [], closed: 0 }] }]);
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => button(container, 'native_create_checkout_branch: native_create_checkout_current')!.click());
        await act(async () => Promise.resolve());
        const panel = () => container.querySelector('[data-testid="folder-panel"][aria-label="native_create_checkout_branch"]') as HTMLElement;
        await act(async () => button(panel(), 'native_where_existing')!.click());
        await act(async () => button(panel(), 'hangar-menu')!.click());
        await act(async () => Promise.resolve());
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.create).toHaveBeenCalledTimes(1);
        const body = calls.create.mock.calls[0][1];
        expect(body.cwd).toBe('/repo/hangar-menu');
        expect(body).not.toHaveProperty('branch');
        expect(body).not.toHaveProperty('new_branch');
      } finally { act(() => root.unmount()); }
    });

    it('toque duplo em Criar cria uma sessão só', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      let release!: (v: { name: string; state: string }) => void;
      calls.create.mockImplementation(() => new Promise((done) => { release = done; }));
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        const create = button(container, 'criar_criar')!;
        await act(async () => { create.click(); create.click(); });
        await act(async () => { release({ name: 'nova', state: 'idle' }); await Promise.resolve(); });
        expect(calls.create).toHaveBeenCalledTimes(1);
      } finally { act(() => root.unmount()); }
    });

    it('rede cai depois do servidor criar: abre a sessão que nasceu em vez de criar outra', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.create.mockRejectedValue(new Error('Network request failed'));
      calls.sessions.mockImplementation(async () => calls.create.mock.calls.map((call) => ({ name: call[1].name, cwd: '/repo/hangar' })));
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        const created = calls.create.mock.calls[0][1].name;
        expect(calls.replace).toHaveBeenCalledWith(`/s/server-b/${created}`);
      } finally { act(() => root.unmount()); }
    });

    it('resposta perdida não abre uma conversa existente com histórico', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.create.mockRejectedValue(new Error('Network request failed'));
      calls.sessions.mockImplementation(async () => calls.create.mock.calls.map((call) => ({ name: call[1].name, cwd: '/repo/hangar' })));
      calls.history.mockResolvedValue([{ id: 'antiga', kind: 'assistant_msg', text: 'Conversa anterior' }]);
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.replace).not.toHaveBeenCalled();
        expect([...container.querySelectorAll('[role="alert"]')].map((node) => node.textContent))
          .toContain('criar_sessao_recuperacao_nao_vazia');
      } finally { act(() => root.unmount()); }
    });

    it('rede cai e não dá para conferir: avisa que a criação ficou incerta e repete com o mesmo nome', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.create.mockRejectedValue(new Error('Network request failed'));
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        calls.sessions.mockRejectedValue(new Error('offline'));
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect([...container.querySelectorAll('[role="alert"]')].map((n) => n.textContent)).toContain('nova_conversa_criacao_incerta');
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.create.mock.calls[1][1].name).toBe(calls.create.mock.calls[0][1].name);
        expect(calls.replace).not.toHaveBeenCalled();
      } finally { act(() => root.unmount()); }
    });

    it('nome digitado que já existe (409 na primeira tentativa) mostra o erro e não abre a sessão antiga', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.create.mockRejectedValue(Object.assign(new Error('nome em uso'), { status: 409 }));
      calls.sessions.mockResolvedValue([{ name: 'antiga', cwd: '/repo/hangar' }]);
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        const field = container.querySelector('textarea[aria-label="comum_nome"]') as HTMLTextAreaElement;
        await act(async () => { field.value = 'antiga'; field.dispatchEvent(new Event('input', { bubbles: true })); });
        await act(async () => button(container, 'criar_criar')!.click());
        await act(async () => Promise.resolve());
        expect(calls.replace).not.toHaveBeenCalled();
        expect([...container.querySelectorAll('[role="alert"]')].map((n) => n.textContent)).toContain('nome em uso');
      } finally { act(() => root.unmount()); }
    });

    it('recusa respondida não vira repetição: o segundo toque no nome em uso não abre a sessão existente', async () => {
      calls.scan.mockResolvedValue({ entries: [folder] });
      calls.create.mockRejectedValue(Object.assign(new Error('nome em uso'), { status: 409, code: 'erro_nome_em_uso' }));
      calls.sessions.mockResolvedValue([{ name: 'antiga', cwd: '/repo/hangar' }]);
      const { container, root } = await renderForm();
      try {
        await pickFolder(container);
        const field = container.querySelector('textarea[aria-label="comum_nome"]') as HTMLTextAreaElement;
        await act(async () => { field.value = 'antiga'; field.dispatchEvent(new Event('input', { bubbles: true })); });
        for (let press = 0; press < 2; press++) {
          await act(async () => button(container, 'criar_criar')!.click());
          await act(async () => Promise.resolve());
        }
        expect(calls.create).toHaveBeenCalledTimes(2);
        expect(calls.replace).not.toHaveBeenCalled();
      } finally { act(() => root.unmount()); }
    });

    it('Cancelar fecha sem criar', async () => {
      const { container, root, onClose } = await renderForm();
      try {
        const cancel = button(container, 'comum_cancelar')!;
        expect(parseFloat(cancel.style.minHeight)).toBeGreaterThanOrEqual(44);
        expect(parseFloat(cancel.style.minWidth)).toBeGreaterThanOrEqual(44);
        await act(async () => cancel.click());
        expect(onClose).toHaveBeenCalledTimes(1);
        expect(calls.create).not.toHaveBeenCalled();
      } finally { act(() => root.unmount()); }
    });
  });
});
