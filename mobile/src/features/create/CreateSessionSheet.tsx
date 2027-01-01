import { useEffect, useMemo, useState, useCallback, useRef, type ComponentProps } from 'react';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { AccessibilityInfo, ActivityIndicator, AppState, BackHandler, Keyboard, Platform, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { resetCreatedChat } from '../../stores/chat';
import { getArchivePorCwd, getCodexAccountsForServer, defaultCodexAccount, getAntigravityAccountsForServer,
  getEnginesForServer, readSessionDefaultsForServer, getConfigForServer, getMeForServer, fetchSessionsForServer, listClaudeConfigsForServer, probeServerResponse,
  modelOptionsForServer, openCodeModelRow, resumeArchivedConversation, getProvidersForServer, createSessionForServer, sanitizeSessionName, getWorktreesForServer,
  commitsLeftOut, folderGitActionForServer, freshBase, getFolderBranchesForServer,
  PrewarmReserve, prewarmSessionForServer, releasePrewarmForServer, getHistory, getRootsForServer, pickFolderRoot,
  isOwnMachine, ownUpdatableServers, placementSuggestionFor, placementRuleOfferFor, placementElsewhereBody,
  type PlacementRuleOffer, type PlacementSuggestion } from '@hangar/core';
import { basename, ctxWindow, providerName, contaComFolga, cotaDaConta, cotaParada, janelaEsgotada, motivoCotaAntiga, resumoCota, CLAUDE_PERMISSION_MODES,
  CREATE_SESSION_PROVIDERS, KIMI_OPEN_PERMISSION_MODES, canChooseSurface, permissionModes, contextRefsPlainText, tagHex } from '@hangar/core';
import type { AccountBadge } from '@hangar/core';
import { useShallow } from 'zustand/react/shallow';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { AccountGlyph } from '../sessions/SessionPlate';
import type { AgentAccount, AntigravityAccount, ArchiveEntry, CodexAccount, ConfigDirInfo, Provider, ModelOption, CotaContaResumo, PickerRow, Server, SessionDefaults, WorktreeChoice, WorktreeRepo } from '@hangar/core';
import { SessionSettingsControl, type FastView } from '../../chat/SessionSettings';
import type { ModeTile } from '../../chat/ModeTiles';
import { permissionLabel, permissionTiles } from '../pills/permissionLabel';
import { onAntigravitySignedIn } from '../accounts/antigravitySignal';
import { antigravityAccountLabel, antigravityLoginText } from '../accounts/antigravity';
import { AgyExtraHint } from './AgyAccountChoice';
import { TourAnchor, useTourAnchor } from '../tour/TourAnchor';
import { FirstChatTutorial } from '../tutorials/FirstChatTutorial';
import { modelEfforts } from '../pills/pills';
import { SettingsList } from '../../ui/SettingsList';
import { OpenCodeModelList } from '../pills/OpenCodeModelList';
import { ensureAgentModels, useAgentModels } from '../../stores/agentModels';
import { useServers } from '../../stores/servers';
import { readProject, rememberProject } from '../../stores/createPreferences';
import { recordOpenCodeModel } from '../../stores/openCodePicker';
import { autoSessionName, NO_PROJECT_CWD, type NewConversationInput } from '../../stores/newConversation';
import { CwdPicker } from './CwdPicker';
import { AccountMenu, accountQuota, type AccountEntry } from './AccountMenu';
import { ChoiceSheet, SheetHoldContext, useLeave, type Leave } from './ChoiceSheet';
import { ACCOUNT_LIGHT_MS } from './ChoiceStage';
import { ChoiceIcon } from './ChoiceParts';
import { MachineSheet, useMachineEntries } from './MachineSheet';
import { isDemoUrl } from '../../net/demo';
import { recentCwds, recentProjects, recentWorktreeCwds, samePath } from './folderGroups';
import { loadErrorText } from './loadError';
import { useCanceledLoadRetry } from './useCanceledLoadRetry';
import { ProviderTrack } from './ProviderChoice';
import { CreateModelPanel, type PermissionChoice } from './CreateModelPanel';
import { DefaultCheck, DefaultProblems, SpreadDefaults, useDefaultChecks } from './DefaultChecks';
import { baseLabel, BranchPicker } from './BranchPicker';
import { CodexContextControl, useCodexContextControl } from './CodexContextControl';
import { AttachmentSlotContext, createAttachmentSlot, NewConversation, type AttachmentSlot, type HomePresentation } from './NewConversation';
import { SPEED_TIERS, speedHint, speedLabel, type Tier } from '../pills/serviceTierControl';
import { QuietPill } from './QuietPill';
import { RowGroup, SettingRow } from './SettingRow';
import { readMachine, rememberMachine } from './choicesPrefs';
import { superficie } from '../../theme/superficie';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import * as m from '@hangar/core/src/paraglide/messages';

/** As máquinas próprias, fora a demonstração, entre as quais o balanceamento escolhe. */
const placementMachines = (list: readonly Server[]) => ownUpdatableServers(list).filter((s) => !isDemoUrl(`${s.baseUrl}/`));

type ProviderProbe = Record<string, { disponivel: boolean; motivo: string | null; default?: boolean }>;
type Choice = Omit<ComponentProps<typeof QuietPill>, 'ref'>;
/** A pílula da conta e, quando há o que escolher, o menu que ela abre. */
type AccountChoice = { pill: Choice; note?: string; accounts?: AccountEntry[]; pick?: (id: string) => void };
type CreateLayout = 'conversation' | 'form' | 'pair';
/** O pedido de abertura do aceite de par: o mesmo da criação, com a pasta só quando escolhida e sem o nome. */
export type PairOpenBody = Omit<NewConversationInput['body'], 'cwd'> & { cwd?: string };
// Em cima só o vão até a pílula da máquina: mais que isso roubaria o toque dela.
const LINK_SLOP = { top: 4, bottom: 12, left: 12, right: 12 };

const NO_AGENTS: AgentAccount[] = [];

/** O id do seletor é o que os favoritos guardam: no Kimi é o alias, como nas outras telas. */
const pickerId = (md: ModelOption) => md.alias ?? valorModelo(md);

function valorModelo(mm: ModelOption): string {
  return mm.provider ? `${mm.provider}/${mm.id}` : mm.id;
}

function PanelSelect({
  value,
  options,
  onChange,
}: {
  value: string;
  options: { value: string; label: string; hint?: string }[];
  onChange: (v: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<View>(null);
  const label = options.find((o) => o.value === value)?.label ?? '—';
  return <>
    <Pressable ref={anchor} onPress={() => setOpen(true)} style={styles.selectBtn} accessibilityRole="button" accessibilityLabel={label}>
      <Text style={styles.selectTxt} numberOfLines={1}>{label}</Text>
      <View style={styles.selectChevron}><Icon name="ChevronsUpDown" size={16} /></View>
    </Pressable>
    <AnchoredPanel open={open} anchor={anchor.current} onClose={() => setOpen(false)} label={label} closeLabel={m.native_close()} radius={12} padding={4}>
      <SettingsList items={options.map((o) => ({ id: o.value, label: o.label, hint: o.hint, selected: o.value === value }))}
        onPick={(id) => { onChange(id); setOpen(false); }} />
    </AnchoredPanel>
  </>;
}

// `layout: 'form'`: o formulário completo em linhas (Nova sessão do menu); `'pair'`: só pasta e escolhas, dentro do aceite de
// par, que manda o corpo pronto por `onPairBody`; o padrão é a conversa nova da inicial.
export function CreateSessionSheet({ onClose, keyboardOffset, home, layout = 'conversation', initial, onPairBody, pairName, onCreated }: {
  onClose?: () => void; keyboardOffset?: number; home?: HomePresentation; layout?: CreateLayout;
  /** Quem abre já sabendo onde e com qual motor do Claude (o assistente do CLIProxyAPI); não vira escolha lembrada.
   *  O Iniciar do Assistente traz também pasta, agente e o pedido, que aparece inteiro com o rótulo `promptLabel`. */
  initial?: { server?: string; engine?: string; cwd?: string; provider?: string; prompt?: string; promptLabel?: string };
  /** A sessão nasceu (com o nome que ganhou). */
  onCreated?: (serverId: string, session: string) => void;
  /** No aceite de par: o pedido de abertura sem o nome, ou `null` enquanto as escolhas não assentaram. */
  onPairBody?: (body: PairOpenBody | null) => void;
  // O nome da sessão que o aceite de par vai abrir: a branch automática sai dele.
  pairName?: string;
}) {
  const servers = useServers((s) => s.servers);
  const activeId = useServers((s) => s.activeId);
  // Máquina pedida por quem abriu, trocada à mão ou qualquer escolha na tela (nome, provedor, modelo, conta, modo, pasta):
  // a troca remontaria o formulário e perderia essas escolhas, então a sugestão que chega depois só mostra o motivo.
  const chosen = useRef(!!initial?.server);
  // Máquina pedida por quem abriu ou trocada à mão: a carga da pasta só oferece outra, sem marcá-la.
  const machinePicked = useRef(!!initial?.server);
  const attachmentSlot = useRef<AttachmentSlot | null>(null);
  attachmentSlot.current ??= createAttachmentSlot();
  const [suggestion, setSuggestion] = useState<PlacementSuggestion | null>(null);
  // A máquina escolhida na pílula vale só para onde a conversa nasce; o servidor ativo é das Configurações.
  const [machine, setMachine] = useState(() => {
    const remembered = readMachine();
    return servers.find((s) => s.id === initial?.server)?.id ?? servers.find((s) => s.id === remembered)?.id
      ?? servers.find((s) => s.id === activeId)?.id ?? servers[0]?.id ?? null;
  });
  // No aceite de par a sessão nasce na máquina da caixa, sem cair noutra.
  const target = layout === 'pair' ? servers.find((s) => s.id === initial?.server)
    : servers.find((s) => s.id === machine) ?? servers.find((s) => s.id === activeId) ?? servers[0];
  // Fixa também o destino que apareceu após a carga das máquinas ou a remoção da escolhida.
  useEffect(() => { if (target && target.id !== machine) setMachine(target.id); }, [machine, target?.id]);
  const pickMachine = useCallback((id: string) => {
    chosen.current = true;
    machinePicked.current = true;
    rememberMachine(id);
    setMachine(id);
  }, []);
  const keepChoice = useCallback(() => { chosen.current = true; }, []);
  // Com uma folha do formulário aberta, ele segue na máquina e na rota de antes; a sugestão que chega nesse tempo só vale se
  // nada foi escolhido na folha.
  const [held, setHeld] = useState<Server | null>(null);
  const sheetsUp = useRef(0);
  const lateSuggestion = useRef<string | null>(null);
  const shownServer = useRef<Server | undefined>(undefined);
  const holdSwitch = useCallback(() => {
    sheetsUp.current++;
    setHeld((now) => now ?? shownServer.current ?? null);
    return () => {
      if (--sheetsUp.current) return;
      setHeld(null);
      const late = lateSuggestion.current;
      lateSuggestion.current = null;
      if (late && !chosen.current) setMachine(late);
    };
  }, []);
  // Uma pergunta por abertura ao servidor ativo; com a tela em "sugerir", a sugerida vence a última lembrada.
  const asked = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => {
    const active = servers.find((s) => s.id === activeId);
    // Com a criação escondida atrás da lista, nada é pedido; a pergunta sai quando ela aparece.
    if (asked.current || chosen.current || !active || !isOwnMachine(active) || home?.mode === 'sessions') return;
    asked.current = true;
    placementSuggestionFor(active, placementMachines(servers)).then((found) => {
      if (!mounted.current || !found) return;
      setSuggestion(found);
      if (sheetsUp.current) lateSuggestion.current = found.serverId;
      else if (!chosen.current) setMachine(found.serverId);
    }, (error: unknown) => console.warn('new_chat_placement_suggestion_unread', error));
  }, [servers, activeId, home?.mode]);
  // A folha de máquinas mora aqui: escolher outra remonta o formulário, e a animação dela continua. O formulário diz qual
  // máquina mostra e o que a escolha faz nele.
  const [machineMenu, setMachineMenu] = useState<{ open: boolean; anchor?: View | null }>({ open: false });
  const [shownMachine, setShownMachine] = useState('');
  const pickShown = useRef<(id: string) => void>(pickMachine);
  // No aceite de par a rota nova não remonta nada: ela entra na hora.
  const heldNow = held && layout !== 'pair' ? servers.find((s) => s.id === held.id) : undefined;
  const shown = !heldNow ? target : held && heldNow.baseUrl !== held.baseUrl ? held : heldNow;
  shownServer.current = shown;
  // O motor é de uma máquina: trocar a pílula de máquina descarta o pedido.
  const initialEngine = initial?.engine && (!initial.server || initial.server === shown?.id) ? initial.engine : undefined;
  // Pasta e agente sugeridos valem na máquina sugerida; o pedido vai junto para qualquer uma.
  const onSuggested = !initial?.server || initial.server === shown?.id;
  const initialProvider = onSuggested ? CREATE_SESSION_PROVIDERS.find((p) => p === initial?.provider) : undefined;
  const initialCwd = onSuggested ? initial?.cwd : undefined;
  // Sem a máquina da caixa na lista não há de onde ler as escolhas: o motivo aparece no lugar delas.
  if (layout === 'pair' && !target) return <Text style={styles.error} accessibilityRole="alert">{m.servidor_nao_existe()}</Text>;
  // No aceite a máquina é fixa: trocar só a rota (rede local, Connect) não pode apagar as escolhas.
  return shown ? <><AttachmentSlotContext.Provider value={attachmentSlot.current}><SheetHoldContext.Provider value={holdSwitch}>
    <CreateSessionForm key={layout === 'pair' ? shown.id : `${shown.id}:${shown.baseUrl}`} active={shown} machines={servers} onPickMachine={pickMachine}
    onOpenMachines={(anchor) => { Keyboard.dismiss(); setMachineMenu({ open: true, anchor }); }} pickShown={pickShown} onShownMachine={setShownMachine}
    machinePicked={machinePicked} suggestion={suggestion} onTouched={keepChoice} onClose={onClose} keyboardOffset={keyboardOffset} home={home} layout={layout} initialEngine={initialEngine}
    onPairBody={onPairBody} pairName={pairName} initialProvider={initialProvider} initialCwd={initialCwd} initialPrompt={initial?.prompt} promptLabel={initial?.promptLabel} onCreated={onCreated} />
  </SheetHoldContext.Provider></AttachmentSlotContext.Provider>
    <MachineSheet machines={servers} shown={shownMachine} suggested={suggestion} open={machineMenu.open} anchor={machineMenu.anchor}
      onPick={(id) => pickShown.current(id)} onClose={() => setMachineMenu((menu) => ({ ...menu, open: false }))} />
  </>
    : home?.mode === 'sessions' ? <View style={{ flex: 1 }}>{home.sessions}</View>
      : <Text accessibilityRole="alert">{m.servidor_nao_existe()}</Text>;
}

function CreateSessionForm({ active, machines, onPickMachine, onOpenMachines, pickShown, onShownMachine, machinePicked, suggestion, onTouched, onClose, keyboardOffset, home, layout, initialEngine, onPairBody, pairName,
  initialProvider, initialCwd, initialPrompt, promptLabel, onCreated }: {
  active: Server; machines: Server[]; onPickMachine: (id: string) => void;
  /** `anchor`: a linha a que o menu se prende, onde a tela já é uma folha. */
  onOpenMachines: (anchor?: View | null) => void; pickShown: { current: (id: string) => void }; onShownMachine: (id: string) => void; machinePicked: { current: boolean }; suggestion: PlacementSuggestion | null; onTouched: () => void;
  onClose?: () => void; keyboardOffset?: number; home?: HomePresentation;
  layout: CreateLayout; initialEngine?: string; onPairBody?: (body: PairOpenBody | null) => void; pairName?: string;
  initialProvider?: Provider; initialCwd?: string; initialPrompt?: string; promptLabel?: string; onCreated?: (serverId: string, session: string) => void;
}) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const machineEntries = useMachineEntries(machines);
  const [initialized, setInitialized] = useState(home?.mode !== 'sessions');
  const enabled = initialized || home?.mode !== 'sessions';
  useEffect(() => {
    if (home?.mode !== 'sessions') setInitialized(true);
  }, [home?.mode]);
  // Modelo e nível escolhidos nesta abertura ou o padrão do servidor; reaplicado quando a lista do provider recarrega.
  const desired = useRef({ model: '', effort: '' });
  // Aplicado uma vez, quando a lista de motores chega; depois a escolha é da pessoa.
  const seededEngine = useRef(initialEngine ?? '');
  // Aberto pelo assistente com um motor: criar (e reservar) antes de ele chegar abriria na conta Claude direta.
  const [seedPending, setSeedPending] = useState(!!initialEngine);

  const [picked, setPicked] = useState<string | null>(null);
  // Worktree escolhida no menu de branch: o repositório dela vem junto, antes de a lista geral carregar.
  const [folderRepo, setFolderRepo] = useState<{ path: string; repo: string } | null>(null);
  const [name, setName] = useState('');
  const [worktree, setWorktree] = useState<WorktreeChoice | null>(null);
  const onWorktree = useCallback((v: WorktreeChoice | null) => setWorktree(v), []);
  // Fora do painel, que desmonta ao fechar: `worktree.base` sozinho não diz se a base foi escolhida ou é o padrão.
  const basePicked = useRef<string | null>(null);
  const [branchTaken, setBranchTaken] = useState(false);
  const [branchOpen, setBranchOpen] = useState(false);
  const [mainBase, setMainBase] = useState<string | null>(null);
  const [accountOpen, setAccountOpen] = useState(false);
  const leaveAccounts = useLeave(accountOpen, () => setAccountOpen(false));
  const [subscreen, setSubscreen] = useState<'model' | null>(null);
  // Só onde a tela já é uma folha; na conversa quem abre o menu de pasta é a NewConversation.
  const [folderOpen, setFolderOpen] = useState(false);
  const leaveFolder = useLeave(folderOpen, () => setFolderOpen(false));
  const [creating, setCreating] = useState(false);
  const [repos, setRepos] = useState<WorktreeRepo[]>([]);
  const [hasSameFolder, setHasSameFolder] = useState(false);
  const [error, setError] = useState('');
  const [configsError, setConfigsError] = useState('');
  const [enginesError, setEnginesError] = useState('');
  const catalogError = [configsError, enginesError].filter(Boolean).join('\n');
  const [configsTry, setConfigsTry] = useState(0);
  const [enginesTry, setEnginesTry] = useState(0);
  const [providersTry, setProvidersTry] = useState(0);
  const [modelsTry, setModelsTry] = useState(0);
  const refreshCatalog = useRef(false);
  const [codexTry, setCodexTry] = useState(0);
  const startConfigsRetry = useCanceledLoadRetry(useCallback(() => setConfigsTry((n) => n + 1), []));
  const startEnginesRetry = useCanceledLoadRetry(useCallback(() => setEnginesTry((n) => n + 1), []));
  const startProvidersRetry = useCanceledLoadRetry(useCallback(() => setProvidersTry((n) => n + 1), []));
  const startModelsRetry = useCanceledLoadRetry(useCallback(() => setModelsTry((n) => n + 1), []));
  const startCodexRetry = useCanceledLoadRetry(useCallback(() => setCodexTry((n) => n + 1), []));
  const [agyTry, setAgyTry] = useState(0);
  const startAgyRetry = useCanceledLoadRetry(useCallback(() => setAgyTry((n) => n + 1), []));
  const [projectWarning, setProjectWarning] = useState('');
  const pickGeneration = useRef(0);
  // A pasta escolhida tem regra de projeto para outra máquina; com o "Abrir na <máquina>", a sessão é pedida para lá.
  const [ruleOffer, setRuleOffer] = useState<PlacementRuleOffer | null>(null);
  const [ruleTaken, setRuleTaken] = useState(false);

  // O inicial vem da sonda de providers, que segue o último provedor que o servidor guardou.
  const [provider, setProvider] = useState<Provider>(initialProvider ?? 'claude');
  // Sem terminal é o `headless_default` do servidor; só vai no pedido o que a pessoa escolher aqui.
  const [headlessPick, setHeadlessPick] = useState<boolean | null>(null);
  // Convidado não lê a configuração do dono: como no desktop, o servidor decide e a tela mostra sem terminal.
  const [modeRead, setModeRead] = useState<{ state: 'loading' | 'guest' } | { state: 'value'; value: boolean } | { state: 'error'; error: string }>({ state: 'loading' });
  const [modeTry, setModeTry] = useState(0);
  const startModeRetry = useCanceledLoadRetry(useCallback(() => setModeTry((n) => n + 1), []));
  const serverHeadless = modeRead.state === 'value' ? modeRead.value : null;
  // Sem escolha nem leitura, não há modo a mostrar nem pedido a montar.
  const modeUnknown = headlessPick === null && (modeRead.state === 'loading' || modeRead.state === 'error');
  const headless = headlessPick ?? serverHeadless ?? true;
  const [providerProbe, setProviderProbe] = useState<ProviderProbe | null>(null);
  const [providersError, setProvidersError] = useState('');
  const providerTouched = useRef(false);
  const [providersLoading, setProvidersLoading] = useState(true);
  const [modelsLoading, setModelsLoading] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [extrasOpen, setExtrasOpen] = useState(false);
  const contextOpen = provider === 'codex' && extrasOpen && (settingsOpen || layout === 'form');
  const context = useCodexContextControl(active, contextOpen);
  const contextBusy = context.busy;
  const [catalogFast, setCatalogFast] = useState(false);
  const [catalogDefault, setCatalogDefault] = useState('');
  const [serviceTier, setServiceTier] = useState<'priority' | 'ultrafast' | undefined>();

  const [codexAccounts, setCodexAccounts] = useState<CodexAccount[]>([]);
  const [codexAccount, setCodexAccount] = useState('');
  const [codexLoading, setCodexLoading] = useState(false);
  const [codexError, setCodexError] = useState('');
  const [codexProgress, setCodexProgress] = useState('');
  const codexGeneration = useRef(0);
  const codexController = useRef<AbortController | null>(null);
  // Conta Google do Antigravity: `agyAccount` é o id da rota (`default` ou o nome da pasta). A adicional só
  // abre sem terminal. Fica vazio até a lista responder ou falhar, e segura a criação até lá.
  const [agyAccounts, setAgyAccounts] = useState<AntigravityAccount[]>([]);
  const [agyPick, setAgyPick] = useState('');
  const [agyListed, setAgyListed] = useState(false);
  // Sem escolha e sem terminal, a da ordem do dono; com terminal, ou antes de saber o modo, a padrão.
  const agyAccount = !agyListed ? '' : agyAccounts.some((account) => account.id === agyPick) ? agyPick
    : (!modeUnknown && headless && agyAccounts.find((account) => account.suggested)?.id) || 'default';
  const [agyInstalled, setAgyInstalled] = useState(true);
  const [agyLoading, setAgyLoading] = useState(false);
  const [agyError, setAgyError] = useState('');
  const mounted = useRef(true);
  const [retomaveis, setRetomaveis] = useState<ArchiveEntry[]>([]);
  const [retomavel, setRetomavel] = useState('');
  const [retomando, setRetomando] = useState(false);
  const archiveGeneration = useRef(0);
  const archiveController = useRef<AbortController | null>(null);

  const [configs, setConfigs] = useState<ConfigDirInfo[]>([]);
  const [configsLoading, setConfigsLoading] = useState(true);
  // Cota por conta no seletor (/api/cotas, chave `claude:<path>`); falha = lista sem número.
  const [cotas, setCotas] = useState<CotaContaResumo[]>([]);
  const [selectedConfig, setSelectedConfig] = useState<string | null>(null);
  const cotaSelecionada = selectedConfig ? cotaDaConta(cotas, selectedConfig) : undefined;
  // Só a escolha à mão no menu de conta desliga a troca automática por cota esgotada.
  const accountTouched = useRef(false);
  // D-003: só vai no pedido a conta que a pessoa escolheu nesta tela. A que a tela sugeriu ou trocou por
  // cota esgotada vai como a que a tela mostra: a regra é a mesma do servidor.
  const [accountChosen, setAccountChosen] = useState(false);
  const [accountSuggested, setAccountSuggested] = useState(false);
  // A conta que o servidor sugere (`/api/cotas/sugestao`): a de mais folga por hora até o reset semanal.
  const [suggestedConfig, setSuggestedConfig] = useState<string | null>(null);
  const suggestionApplied = useRef(false);
  // Conta (caminho) que a troca por cota deixou para trás; a linha acima da pílula oferece abrir nela.
  const [switchedFrom, setSwitchedFrom] = useState('');
  // A conta a 95% ou mais em que a pessoa mandou abrir: vai `force_account` enquanto ela for a escolhida.
  const [forcedPath, setForcedPath] = useState('');
  const forceAccount = !!forcedPath && forcedPath === selectedConfig;
  const contaLabel = (path: string) => configs.find((c) => c.path === path)?.label ?? basename(path);
  const [motores, setMotores] = useState<Awaited<ReturnType<typeof getEnginesForServer>>['motores']>({});
  const [engine, setEngine] = useState('');
  const [modelos, setModelos] = useState<ModelOption[]>([]);
  const [modelo, setModelo] = useState('');
  const [subagente, setSubagente] = useState('');
  const [esforco, setEsforco] = useState('');
  const [permissao, setPermissao] = useState('');
  const [loadedDefaultsKey, setLoadedDefaultsKey] = useState<string | null>(null);
  // O padrão gravado no servidor para o escopo da chave: marca a caixa "Usar como padrão".
  const [savedDefault, setSavedDefault] = useState<{ key: string; value: SessionDefaults | null } | null>(null);
  const [defaultsError, setDefaultsError] = useState('');
  const [defaultsTry, setDefaultsTry] = useState(0);
  // Sem escolha nem padrão salvo, o Antigravity e o OpenCode abrem no modo que o servidor diz (o padrão do Claude da máquina).
  const [agyDefaultMode, setAgyDefaultMode] = useState<{ terminal: string | null; headless: string | null }>({ terminal: null, headless: null });
  const engineConfig = provider === 'claude' ? motores[engine] : undefined;
  const proxyEngine = !!(engineConfig?.cliproxy_accounts || engineConfig?.cliproxy_binding);
  const boundAccount = engineConfig?.cliproxy_bound_account;
  const engineAccount = boundAccount?.account;
  const bindingBlocked = !!engineConfig?.cliproxy_binding && !engineAccount;
  const proxyQuota = engineConfig?.cliproxy_binding ? cotas.find(c => c.id === `cliproxy-binding:${engineConfig.cliproxy_binding}`) : undefined;
  const defaultsKey = `${provider}:${provider === 'claude' ? engine : ''}:${engineAccount ?? ''}:${engineConfig?.cliproxy_binding ?? ''}`;
  const defaultsReady = loadedDefaultsKey === defaultsKey;
  const previousDefaults = useRef<{ key: string; engine: string | null } | null>(null);
  const choiceTouched = useRef(false);
  // O modelo pedido veio de outro agente: a troca de escopo não pode apagá-lo.
  const pickedElsewhere = useRef(false);
  // O nome desse modelo até a lista da conta escolhida confirmar que o tem.
  const awaitedModel = useRef('');
  const [missingModel, setMissingModel] = useState('');
  const permissionTouched = useRef(false);
  const [listaReduzida, setListaReduzida] = useState(false);
  const [erroModelos, setErroModelos] = useState('');

  const contaCodex = codexAccounts.find((account) => account.id === codexAccount);
  const codexReady = provider !== 'codex' || (!!active && !!contaCodex && contaCodex.auth.status === 'connected' && !codexLoading);
  const contaAgy = agyAccounts.find((account) => account.id === agyAccount);
  // Lista que falhou abre na padrão; a conta que o agy diz estar fora não abre.
  const agyReady = provider !== 'antigravity' || (!agyLoading && !!agyAccount && agyInstalled && contaAgy?.logado !== false);
  // Conta adicional do Antigravity: só abre sem terminal, então a escolha de terminal fica presa.
  const agyExtra = provider === 'antigravity' && contaAgy?.padrao === false;
  // A sugerida sai se a pessoa pedir o terminal; só a escolhida à mão prende o modo.
  const agyLocked = agyExtra && agyPick === agyAccount;
  const esforcosDoModelo = (value: string) => modelEfforts(provider, modelos, value);
  const effortByModel = provider === 'codex' || provider === 'opencode';
  const selectedModel = modelos.find((model) => valorModelo(model) === modelo || model.id === modelo);
  const defaultModel = modelos.find((md) => md.id === catalogDefault || valorModelo(md) === catalogDefault)
    ?? modelos.find((md) => md.id === 'default');
  const displayModel = modelo ? selectedModel : defaultModel;
  // Os níveis são do modelo: no "Padrão", os do modelo que ele abre, e escolher um fixa esse modelo.
  const effortModel = modelo || (defaultModel && defaultModel.id !== 'default' ? valorModelo(defaultModel) : '');
  const niveisEsforco = esforcosDoModelo(effortByModel ? effortModel : modelo);
  const codexFastModel = selectedModel ?? displayModel;
  const fastVisible = provider === 'codex' || (provider === 'claude' && !!engine && catalogFast);
  const fastOffered = provider === 'codex'
    ? codexFastModel?.id !== 'default' && codexFastModel?.service_tiers?.some((tier) => tier.id === 'priority' && tier.hidden !== true) === true
    : fastVisible && (selectedModel ?? displayModel)?.supports_fast === true;
  const fastAvailable = !modelsLoading && fastOffered;
  // Ultra Fast: tier do modelo no Codex (contas Pro); no motor, a conta fixa escolhida precisa ser Pro.
  const ultrafastOffered = fastOffered && (provider === 'codex'
    ? codexFastModel?.service_tiers?.some((tier) => tier.id === 'ultrafast' && tier.hidden !== true) === true
    : (selectedModel ?? displayModel)?.supports_ultrafast === true);
  const ultrafastAvailable = !modelsLoading && ultrafastOffered;
  // Lista em leitura não diz que a velocidade saiu: a escolha só cai com o catálogo na mão.
  useEffect(() => { if (!modelsLoading && !fastOffered) setServiceTier(undefined); }, [modelsLoading, fastOffered]);
  useEffect(() => { if (!modelsLoading && !ultrafastOffered) setServiceTier((cur) => cur === 'ultrafast' ? undefined : cur); }, [modelsLoading, ultrafastOffered]);
  const speed = fastOffered && serviceTier ? serviceTier : 'default';

  useEffect(() => {
    mounted.current = true;
    return () => {
    mounted.current = false;
    pickGeneration.current++;
    codexGeneration.current++;
    archiveGeneration.current++;
    codexController.current?.abort();
    archiveController.current?.abort();
    };
  }, []);

  useEffect(() => {
    setCodexAccounts([]);
    setCodexAccount('');
    setCodexProgress('');
    setRetomando(false);
  }, [provider, active]);

  useEffect(() => {
    if (!enabled) return;
    const generation = ++codexGeneration.current;
    codexController.current?.abort();
    const controller = new AbortController();
    const retry = startCodexRetry();
    codexController.current = controller;
    setCodexError('');
    if (provider !== 'codex' || !active) {
      setCodexLoading(false);
      return () => { retry.cancel(); controller.abort(); codexGeneration.current++; };
    }
    setCodexLoading(true);
    void getCodexAccountsForServer(active, controller.signal)
      .then((accounts) => {
        if (generation !== codexGeneration.current || controller.signal.aborted) return;
        setCodexAccounts(accounts);
        setCodexAccount((current) => accounts.some((account) => account.id === current) ? current
          : defaultCodexAccount(accounts)?.id ?? '');
      })
      .catch((cause: unknown) => {
        if (generation !== codexGeneration.current || controller.signal.aborted) return;
        setCodexError(loadErrorText(cause, m.codex_ui_login_error()));
        retry.failed(cause);
      })
      .finally(() => {
        if (generation === codexGeneration.current && !controller.signal.aborted) setCodexLoading(false);
      });
    return () => { retry.cancel(); controller.abort(); codexGeneration.current++; };
  }, [enabled, provider, active, active?.id, active?.baseUrl, active?.token, codexTry, startCodexRetry]);

  // Retomar uma carga não desfaz escolhas: só a mudança de destino limpa o formulário.
  useEffect(() => {
    setConfigs([]);
    setSelectedConfig(null);
    accountTouched.current = false;
    setAccountChosen(false);
    setAccountSuggested(false);
    setSuggestedConfig(null);
    suggestionApplied.current = false;
    providerTouched.current = false;
    setSwitchedFrom('');
    setForcedPath('');
    setAgyAccounts([]);
    setAgyPick('');
    setAgyListed(false);
    setAgyInstalled(true);
    setMotores({});
    setEngine('');
    setCotas([]);
    setProviderProbe(null);
    // Pela identidade da máquina: renovar o token (novo objeto, mesmo destino) não desfaz o motor escolhido.
  }, [active?.id, active?.baseUrl]);

  useEffect(() => {
    if (!enabled) return;
    if (provider !== 'antigravity') {
      setAgyLoading(false);
      setAgyError('');
      return;
    }
    let alive = true;
    const controller = new AbortController();
    const retry = startAgyRetry();
    setAgyLoading(true);
    setAgyError('');
    // "Ausente" só com a resposta desta máquina; leitura que falha não diz que o agy falta.
    setAgyInstalled(true);
    void getAntigravityAccountsForServer(active, controller.signal)
      .then((r) => {
        if (!alive) return;
        setAgyInstalled(r.instalado);
        setAgyAccounts(r.contas);
        setAgyListed(true);
      })
      .catch((cause: unknown) => {
        if (!alive) return;
        setAgyError(loadErrorText(cause, m.mobile_antigravity_accounts_error()));
        // Sem a lista, abre na padrão do mesmo jeito.
        setAgyListed(true);
        retry.failed(cause);
      })
      .finally(() => { if (alive) setAgyLoading(false); });
    return () => { alive = false; retry.cancel(); controller.abort(); };
  }, [enabled, provider, active, active?.id, active?.baseUrl, active?.token, agyTry, startAgyRetry]);

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    const retry = startConfigsRetry();
    setConfigsError('');
    setConfigsLoading(true);
    void listClaudeConfigsForServer(active)
      .then((cs) => {
        if (!alive) return;
        setConfigs(cs);
        const sel = cs.find((c) => c.active)?.path ?? cs[0]?.path ?? null;
        // Retomar a carga não desfaz a conta que a pessoa já escolheu.
        setSelectedConfig((current) => cs.some((c) => c.path === current) ? current : sel);
      })
      .catch((cause: unknown) => {
        if (!alive) return;
        setConfigsError(loadErrorText(cause, m.criar_sessao_erro()));
        retry.failed(cause);
      })
      .finally(() => { if (alive) setConfigsLoading(false); });
    return () => { alive = false; retry.cancel(); };
  }, [enabled, active, configsTry, startConfigsRetry]);

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    const controller = new AbortController();
    const retry = startProvidersRetry();
    setProvidersLoading(true);
    setProvidersError('');
    // Sonda falhou: todos ficam oferecidos, e o backend recusa o que não estiver instalado.
    void getProvidersForServer(active, controller.signal)
      .then((probe) => {
        if (!alive) return;
        setProviderProbe(probe);
        const preferred = CREATE_SESSION_PROVIDERS.find((p) => probe[p]?.default && probe[p]?.disponivel);
        if (!providerTouched.current && !initialEngine && !initialProvider && preferred && preferred !== provider && (providersTry === 0 || !probe[provider]?.disponivel)) {
          desired.current = { model: '', effort: '' };
          setProvider(preferred);
        }
      })
      .catch((cause: unknown) => {
        if (!alive) return;
        if (!providerTouched.current) setProvidersError(loadErrorText(cause, m.criar_providers_erro()));
        retry.failed(cause);
      })
      .finally(() => { if (alive) setProvidersLoading(false); });
    return () => { alive = false; retry.cancel(); controller.abort(); };
  }, [enabled, active, providersTry, startProvidersRetry]);

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    void probeServerResponse(active, '/api/cotas')
      .then((response) => {
        if (!response.ok) throw new Error(String(response.status));
        return response.json() as Promise<CotaContaResumo[]>;
      })
      .then((cs) => {
        if (alive) setCotas(cs);
      })
      .catch(() => {});
    // 404 = nenhuma conta com cota lida: fica a ativa, sem aviso.
    void probeServerResponse(active, '/api/cotas/sugestao')
      .then((response) => {
        if (response.status === 404) return null;
        if (!response.ok) throw new Error(String(response.status));
        return response.json() as Promise<{ path?: string }>;
      })
      .then((suggestion) => {
        if (alive) setSuggestedConfig(suggestion?.path ?? null);
      })
      .catch((error: unknown) => console.warn('new_chat_account_suggestion_unread', error));
    return () => { alive = false; };
  }, [enabled, active]);

  // O modo que o servidor vai usar: a tela o mostra e espera por ele, e o pedido não o leva.
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    const retry = startModeRetry();
    setModeRead({ state: 'loading' });
    // Servidor sem `/api/me` (404) é de antes dos convidados: só o dono chega a ele.
    void getMeForServer(active).catch((cause: { status?: number }) => {
      if (cause?.status === 404) return { role: 'owner' as const };
      throw cause;
    })
      .then(async (me) => {
        if (me.role === 'guest') { if (alive) setModeRead({ state: 'guest' }); return; }
        const value = (await getConfigForServer(active)).campos?.headless_default?.valor;
        if (alive) setModeRead({ state: 'value', value: typeof value === 'boolean' ? value : true });
      })
      .catch((cause: unknown) => {
        if (!alive) return;
        setModeRead({ state: 'error', error: loadErrorText(cause, m.criar_sessao_erro()) });
        retry.failed(cause);
      });
    return () => { alive = false; retry.cancel(); };
  }, [enabled, active, modeTry, startModeRetry]);

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    const retry = startEnginesRetry();
    setEnginesError('');
    void getEnginesForServer(active)
      .then((r) => {
        if (alive) {
          setMotores(r.motores);
          // Motor pedido que sumiu segura a criação até a pessoa escolher outro provedor ou motor; a semente fica
          // para a próxima leitura (outra máquina, nova tentativa) não liberar a criação sem motor.
          const seed = seededEngine.current;
          if (seed && r.motores[seed]) { seededEngine.current = ''; setEngine(seed); setSeedPending(false); }
          else if (seed) setEnginesError(m.mobile_create_engine_missing());
          else setSeedPending(false);
          if (r.arquivo_corrompido) setEnginesError(m.criar_motores_erro());
        }
      })
      .catch((cause: unknown) => {
        if (!alive) return;
        setEnginesError(loadErrorText(cause, m.criar_motores_erro()));
        retry.failed(cause);
      });
    return () => { alive = false; retry.cancel(); };
  }, [enabled, active, enginesTry, startEnginesRetry]);

  const catalogEngine = provider === 'claude' ? engine || null : null;
  const catalogConfig = provider === 'codex' || provider === 'antigravity' || provider === 'opencode' ? null : selectedConfig;
  const catalogAccount = provider === 'codex' ? codexAccount : provider === 'antigravity' ? agyAccount : null;

  useEffect(() => {
    if (!enabled) return;
    const controller = new AbortController();
    let alive = true;
    const previous = previousDefaults.current;
    previousDefaults.current = { key: defaultsKey, engine: catalogEngine };
    const elsewhere = pickedElsewhere.current;
    pickedElsewhere.current = false;
    if (!elsewhere && previous && previous.key !== defaultsKey && (previous.engine || catalogEngine)) {
      desired.current = { model: '', effort: '' };
      choiceTouched.current = false;
    }
    setDefaultsError('');
    setLoadedDefaultsKey(null);
    setPermissao('');
    setAgyDefaultMode({ terminal: null, headless: null });
    permissionTouched.current = false;
    const query = [active, provider, catalogEngine, controller.signal] as const;
    const request = engineAccount ? readSessionDefaultsForServer(...query, engineAccount) : readSessionDefaultsForServer(...query);
    void request.then(({ defaults: value, accountPermission, accountPermissionHeadless }) => {
        if (!alive) return;
        setAgyDefaultMode({ terminal: accountPermission, headless: accountPermissionHeadless });
        if (value && !choiceTouched.current) desired.current = { model: value.model, effort: value.effort };
        if (!permissionTouched.current) setPermissao(value?.permission ?? '');
        setSavedDefault({ key: defaultsKey, value: value ?? null });
        setLoadedDefaultsKey(defaultsKey);
      })
      .catch((cause: unknown) => {
        if (alive) setDefaultsError(loadErrorText(cause, m.criar_sessao_erro()));
      });
    return () => { alive = false; controller.abort(); };
  }, [enabled, active, provider, catalogEngine, engineAccount, defaultsKey, defaultsTry]);

  // modelos quando o destino efetivo do catálogo muda
  useEffect(() => {
    // reset incondicional — igual à PWA (CreateSessionSheet.svelte:141), evita vazar modelo/esforço pro Codex
    setModelo('');
    setModelos([]);
    setCatalogFast(false);
    setCatalogDefault('');
    setServiceTier(undefined);
    setEsforco('');
    setSubagente('');
    refreshCatalog.current = false;
  }, [provider, catalogEngine, catalogConfig, catalogAccount, engineAccount, active]);

  useEffect(() => {
    if (!enabled) return;
    setModelsLoading(false);
    if (!defaultsReady) return;
    if (!CREATE_SESSION_PROVIDERS.includes(provider)) {
      setModelos([]);
      setListaReduzida(false);
      setErroModelos('');
      return;
    }
    if ((provider === 'codex' || provider === 'antigravity') && (!active || !catalogAccount)) {
      setModelos([]);
      setListaReduzida(false);
      setErroModelos('');
      return;
    }
    let alive = true;
    const controller = new AbortController();
    const retry = startModelsRetry();
    setErroModelos('');
    setModelsLoading(true);
    // Só volta o que a lista nova ainda oferece; o resto abre no padrão.
    const restore = (models: ModelOption[]) => {
      const { model, effort } = desired.current;
      const found = model ? models.find((md) => valorModelo(md) === model || md.id === model || md.alias === model) : undefined;
      if (found) setModelo(found.alias === model ? valorModelo(found) : model);
      setMissingModel(found ? '' : awaitedModel.current);
      if (found) awaitedModel.current = '';
      // O nível salvo é do modelo salvo: sem o modelo, sai com ele.
      const levels = model && !found ? [] : modelEfforts(provider, models, found ? valorModelo(found) : '');
      setEsforco(levels.includes(effort) ? effort : '');
    };
    const query = [active, provider, catalogEngine, catalogConfig, catalogAccount, controller.signal] as const;
    // Vale até a lista chegar ou o destino mudar: a repetição automática ainda é a atualização pedida.
    const refresh = refreshCatalog.current;
    const chosen = selectedModel;
    const request = refresh ? modelOptionsForServer(...query, engineAccount, true)
      : engineAccount ? modelOptionsForServer(...query, engineAccount) : modelOptionsForServer(...query);
    void request
      .then((r) => {
        if (!alive) return;
        setModelos(r.models);
        setCatalogFast(r.kind === 'engine' && r.supports_fast === true);
        setCatalogDefault(r.default ?? '');
        setListaReduzida(r.reduced);
        if (refresh) {
          refreshCatalog.current = false;
          const offers = (value: string) => r.models.some((md) => valorModelo(md) === value || md.id === value);
          setSubagente((cur) => (offers(cur) ? cur : ''));
          if (chosen && !offers(valorModelo(chosen))) { awaitedModel.current = chosen.name ?? chosen.id; setModelo(''); }
        }
        restore(r.models);
      })
      .catch((e) => {
        if (!alive) return;
        setErroModelos(loadErrorText(e, m.criar_modelos_erro()));
        // Atualização pedida pela pessoa: a lista que já estava na tela continua valendo.
        if (!refresh) { setModelos([]); restore([]); }
        retry.failed(e);
      })
      .finally(() => { if (alive) setModelsLoading(false); });
    return () => {
      alive = false;
      retry.cancel();
      controller.abort();
    };
  }, [enabled, defaultsReady, provider, catalogEngine, catalogConfig, catalogAccount, engineAccount, active, active?.id, active?.baseUrl, active?.token, modelsTry, startModelsRetry]);

  useEffect(() => {
    if (!enabled) return;
    const generation = ++archiveGeneration.current;
    archiveController.current?.abort();
    const controller = new AbortController();
    archiveController.current = controller;
    setRetomaveis([]);
    setRetomavel('');
    setRetomando(false);
    if (provider !== 'codex' || !picked || !active || !codexAccount) return () => { controller.abort(); archiveGeneration.current++; };
    void getArchivePorCwd(picked, null, 'codex', codexAccount, active, controller.signal)
      .then((entries) => {
        if (generation !== archiveGeneration.current || controller.signal.aborted) return;
        setRetomaveis(entries.filter((entry) => !entry.live));
      })
      .catch(() => {
        if (generation === archiveGeneration.current && !controller.signal.aborted) setRetomaveis([]);
      });
    return () => { controller.abort(); archiveGeneration.current++; };
  }, [enabled, provider, picked, codexAccount, active, active?.id, active?.baseUrl, active?.token]);

  // Conta lembrada (ou a ativa) a 95% ou mais sai sozinha para a de mais folga, a regra do servidor, como no
  // PC e no web; a troca não é gravada como escolha, e motor escolhido não passa por aqui.
  useEffect(() => {
    if (provider !== 'claude' || engine || accountTouched.current || configsLoading) return;
    const target = contaComFolga(selectedConfig, configs, cotas);
    if (!target || target === selectedConfig) return;
    const from = selectedConfig ?? '';
    setSelectedConfig(target);
    setSwitchedFrom(from);
    AccessibilityInfo.announceForAccessibility(m.new_chat_account_switched({ conta: contaLabel(from) }));
  }, [provider, engine, configs, cotas, selectedConfig, configsLoading]);

  // Sem escolha, a tela mostra a conta que o servidor sugere, uma vez só: a pessoa não vê a conta trocar debaixo dela.
  // Só a que troca a conta mostrada vai no pedido; igual à mostrada, o servidor decide na hora de criar.
  useEffect(() => {
    if (suggestionApplied.current || provider !== 'claude' || engine || accountTouched.current || switchedFrom || configsLoading) return;
    if (!suggestedConfig || !configs.some((c) => c.path === suggestedConfig)) return;
    suggestionApplied.current = true;
    // Trocar a conta relê o catálogo e limpa modelo e subagente: com a escolha feita, a sugestão chegou tarde.
    if (choiceTouched.current || subagente) return;
    if (suggestedConfig === selectedConfig) return;
    setSelectedConfig(suggestedConfig);
    setAccountSuggested(true);
  }, [provider, engine, configs, suggestedConfig, selectedConfig, configsLoading, switchedFrom, subagente]);

  // A lista de máquinas muda de identidade a cada leitura: dependência dela refaria a varredura do seletor de pasta.
  const machinesRef = useRef(machines);
  machinesRef.current = machines;
  // O que vale para a pasta anterior sai: resposta atrasada dela não volta (`pickGeneration`).
  const resetPick = useCallback(() => {
    const generation = ++pickGeneration.current;
    setWorktree(null);
    basePicked.current = null;
    setBranchTaken(false);
    setError('');
    setProjectWarning('');
    setHasSameFolder(false);
    setRuleOffer(null);
    setRuleTaken(false);
    return generation;
  }, []);

  const handlePick = useCallback(async (p: string, root?: string) => {
    const generation = resetPick();
    setPicked(p);
    // A pasta do aceite de par não vira a pasta de abertura da nova sessão.
    if (root && layout !== 'pair') {
      try { rememberProject(active.id, { root, cwd: p }); }
      catch { setProjectWarning(m.criar_projeto_salvar_erro()); }
    }
    // No aceite de par a máquina é a da caixa: a regra de projeto não oferece outra.
    if (p !== NO_PROJECT_CWD && layout !== 'pair' && isOwnMachine(active)) {
      placementRuleOfferFor(active, placementMachines(machinesRef.current), p).then((offer) => {
        if (!mounted.current || generation !== pickGeneration.current) return;
        setRuleOffer(offer);
        // A carga já marca a outra máquina; a regra espera o clique. Máquina, conta ou motor escolhidos aqui ficam.
        if (offer?.mark && !machinePicked.current) setRuleTaken(true);
      }, (cause: unknown) => console.warn('new_chat_project_rule_unread', cause));
    }
    // O aviso de pasta com sessão não aparece no aceite de par: a lista não é lida.
    if (layout === 'pair') return;
    try {
      const sessions = await fetchSessionsForServer(active);
      if (!mounted.current || generation !== pickGeneration.current) return;
      setHasSameFolder(sessions.some((s) => s.cwd === p));
    } catch (cause: unknown) {
      if (!mounted.current || generation !== pickGeneration.current) return;
      setError(cause instanceof Error ? cause.message : m.criar_sessao_erro());
    }
  }, [active, machinePicked, layout, resetPick]);
  // Escolha da pessoa, não a pasta que o seletor marca sozinho ao abrir: a sugestão de máquina que chega depois não a tira.
  const pickByHand = useCallback((p: string, root?: string) => { onTouched(); return handlePick(p, root); }, [handlePick, onTouched]);
  // Sem pasta, o aceite de par abre a sessão onde o servidor decidir; a resposta da pasta anterior não volta.
  const clearPick = useCallback(() => {
    resetPick();
    setPicked(null);
    setFolderOpen(false);
  }, [resetPick]);

  // O formulário abre na última pasta usada nesta máquina, como a conversa nova. Uma vez por montagem:
  // o objeto do servidor muda de identidade (rede local, token) e não pode desfazer a escolha da pessoa.
  const prePicked = useRef(false);
  useEffect(() => {
    if (layout !== 'form' || prePicked.current) return;
    prePicked.current = true;
    const saved = initialCwd ? { cwd: initialCwd } : readProject(active.id);
    if (saved) void handlePick(saved.cwd);
  }, [layout, active.id, handlePick, initialCwd]);

  // Uma leitura por abertura, para todos os seletores de pasta desta tela. Só agrupa worktrees: sem
  // ela (convidado, falha) a lista sai plana como antes.
  useEffect(() => {
    if (!enabled) return;
    const controller = new AbortController();
    getWorktreesForServer(active, controller.signal, { sizes: false })
      .then((r) => { if (!controller.signal.aborted) setRepos(r); })
      .catch(() => {});
    return () => controller.abort();
  }, [enabled, active.id]);

  // Android: o voltar do aparelho sai da subtela de modelo antes de fechar o formulário.
  useEffect(() => {
    if (!subscreen || Platform.OS !== 'android') return;
    const sub = BackHandler.addEventListener('hardwareBackPress', () => { setSubscreen(null); return true; });
    return () => sub.remove();
  }, [subscreen]);

  // Nome em branco: o store gera projeto + sufixo da tentativa.
  const canHeadless = canChooseSurface(provider);
  const headlessField = agyExtra ? { headless: true } : canHeadless && headlessPick !== null ? { headless: headlessPick } : {};
  const sessionHeadless = agyExtra || (canHeadless && headless);
  // Um `manual` salvo como padrão não vale com terminal: a linha mostra o padrão e o pedido não o leva.
  const agyModes = permissionModes(provider === 'opencode' ? 'opencode' : 'antigravity', sessionHeadless);
  const agyPermission = agyModes.includes(permissao) ? permissao : '';
  const agyDefaultShown = sessionHeadless ? agyDefaultMode.headless : agyDefaultMode.terminal;
  const agyDefaultLabel = agyDefaultShown && agyModes.includes(agyDefaultShown)
    ? m.criar_padrao_modo({ modo: permissionLabel(agyDefaultShown) }) : m.criar_padrao();
  const settings: Omit<NewConversationInput['body'], 'cwd'> = provider === 'codex'
    // Permissão do Codex só vale sem terminal; o corpo só existe com o modo já conhecido.
    ? { provider: 'codex', model: modelo || null, effort: esforco || null, permission_mode: headless ? permissao || null : null, codex_account: codexAccount, ...headlessField }
    : provider === 'antigravity'
    // A conta padrão (~/.gemini) vai sem pasta, ou como `default` se escolhida à mão ou se a ordem do dono abriria outra; o esforço vem no id do modelo.
    ? { provider, config_dir: agyExtra && contaAgy ? contaAgy.pasta : agyPick === 'default' || agyAccounts.some((account) => account.suggested && !account.padrao) ? 'default' : null, model: modelo || null,
      permission_mode: agyPermission || null, ...headlessField }
    : {
      provider,
      // A conta sugerida ou trocada pela cota também vai: é a que a tela mostra.
      config_dir: provider === 'claude' && (accountChosen || accountSuggested || !!switchedFrom) ? selectedConfig : null,
      ...(provider === 'claude' && !engine && forceAccount ? { force_account: true } : {}),
      engine: provider === 'claude' ? engine || null : null,
      ...(engineAccount ? { engine_account: engineAccount, engine_binding: engineConfig?.cliproxy_binding } : {}),
      model: (provider === 'claude' || provider === 'pi' || provider === 'kimi' || provider === 'omp' || provider === 'opencode') ? modelo || null : null,
      effort: (provider === 'claude' || provider === 'pi' || provider === 'omp' || provider === 'opencode') ? esforco || null : null,
      permission_mode: provider === 'claude' || provider === 'kimi' ? permissao || null : provider === 'opencode' ? agyPermission || null : null,
      subagent_model: provider === 'claude' && !engine ? subagente || null : null,
      ...headlessField,
    };
  const choicesReady = defaultsReady && !(canHeadless && modeUnknown && !agyExtra) && !bindingBlocked && !seedPending && !modelsLoading && codexReady && agyReady && !providersLoading && (!providersError || providerTouched.current);
  const opening = { ...settings, ...(fastAvailable && serviceTier ? { service_tier: serviceTier } : {}), remember_provider: true };
  const body = picked && choicesReady ? { ...opening, cwd: picked, ...(name.trim() ? { name: name.trim() } : {}), ...(worktree ?? {}),
    ...(initialPrompt?.trim() ? { initial_prompt: initialPrompt } : {}) } : null;
  // O aceite de par pede o mesmo corpo, com a pasta opcional; o nome é do campo do aceite.
  // Os mesmos bloqueios do Criar: branch nova com nome já usado ou contexto do Codex sendo gravado.
  const pairBlocked = contextBusy || !!(worktree?.new_branch && branchTaken);
  // Worktree nova sem branch digitada: a branch é o nome do aceite, a mesma que o seletor de branch confere.
  const pairBranch = sanitizeSessionName(pairName ?? '') || 'sessao';
  const pairBody: PairOpenBody | null = layout === 'pair' && choicesReady && !pairBlocked ? { ...opening, ...(picked && picked !== NO_PROJECT_CWD ? { cwd: picked } : {}), ...(worktree ?? {}),
    ...(worktree?.new_branch && !worktree.branch?.trim() ? { branch: pairBranch } : {}) } : null;
  // O corpo é objeto novo a cada desenho: o pai só ouve quando o conteúdo muda.
  const pairKey = pairBody ? JSON.stringify(pairBody) : '';
  const pairListener = useRef(onPairBody);
  pairListener.current = onPairBody;
  const pairLatest = useRef(pairBody);
  pairLatest.current = pairBody;
  useEffect(() => { if (layout === 'pair') pairListener.current?.(pairLatest.current); }, [layout, pairKey]);

  // Reserva pré-aquecida enquanto a tela está aberta, na frente e compondo; o form remonta por
  // máquina, então desmontar também cobre a troca de servidor.
  const reserve = useRef<PrewarmReserve | null>(null);
  reserve.current ??= new PrewarmReserve({ reserve: prewarmSessionForServer, release: releasePrewarmForServer });
  const [foreground, setForeground] = useState(() => AppState.currentState !== 'background');
  useEffect(() => {
    const sub = AppState.addEventListener('change', (next) => setForeground(next !== 'background'));
    return () => sub.remove();
  }, []);
  // Login feito fora desta tela (navegador, Contas, outra máquina): voltar ao app ou entrar pela tela de Contas relê a conta.
  const agySignedOut = provider === 'antigravity' && contaAgy?.logado === false;
  const wasForeground = useRef(foreground);
  useEffect(() => {
    const back = foreground && !wasForeground.current;
    wasForeground.current = foreground;
    if (back && agySignedOut) setAgyTry((n) => n + 1);
  }, [foreground, agySignedOut]);
  const agyServerId = active?.id;
  useEffect(() => onAntigravitySignedIn((serverId) => {
    if (serverId === agyServerId) setAgyTry((n) => n + 1);
  }), [agyServerId]);
  useEffect(() => () => reserve.current?.release(), []);
  // A reserva só sobe sem terminal; sem escolha, ela leva o modo lido do servidor, o mesmo que a criação vai resolver.
  const reserveBody = foreground && home?.mode !== 'sessions' && layout !== 'pair' && body
    ? (headlessPick === null && canHeadless && !agyExtra && serverHeadless !== null ? { ...body, headless: serverHeadless } : body) : null;
  const reserveKey = reserveBody ? JSON.stringify(reserveBody) : '';
  useEffect(() => { reserve.current?.update(active, reserveBody); }, [active, reserveKey]);
  const takePrewarm = useCallback(() => reserve.current?.take() ?? null, []);
  const resumePrewarm = useCallback(() => reserve.current?.resume(), []);

  // A escolha de agora no formato do padrão do servidor; a permissão é a que iria no pedido.
  const defaultPermission = provider === 'claude' || provider === 'kimi' ? permissao : provider === 'codex' ? (sessionHeadless ? permissao : '')
    : provider === 'antigravity' || provider === 'opencode' ? agyPermission : '';
  // Gravação de um escopo que já saiu não cobre o padrão lido do escopo novo.
  const onDefaultSaved = useCallback((key: string, value: SessionDefaults | null) =>
    setSavedDefault((cur) => (cur && cur.key !== key ? cur : { key, value })), []);
  const defaultChecks = useDefaultChecks({ server: active,
    scope: { key: defaultsKey, provider, engine: catalogEngine, engineAccount: engineAccount ?? null },
    choice: { model: modelo, effort: esforco, permission: defaultPermission },
    saved: savedDefault?.key === defaultsKey ? savedDefault.value : null, onSaved: onDefaultSaved });
  // Como no PC: só com a lista de modelos lida e o padrão do servidor conhecido.
  const defaultsUsable = !retomavel && defaultsReady && !modelsLoading && (!erroModelos || !!modelos.length) && !bindingBlocked;
  // No pé a caixa fica no lugar, apagada, para a lista não mudar de altura enquanto carrega.
  const defaultCheckShown = !retomavel && !bindingBlocked;

  // Nada daqui é guardado no aparelho: o padrão da próxima abertura é o do servidor.
  const chooseProvider = (p: Provider) => {
    onTouched();
    providerTouched.current = true;
    seededEngine.current = '';
    setSeedPending(false);
    setProvidersError('');
    if (p === provider) return;
    awaitedModel.current = '';
    setMissingModel('');
    choiceTouched.current = false;
    desired.current = { model: '', effort: '' };
    setProvider(p);
  };
  const chooseModel = (v: string) => {
    awaitedModel.current = '';
    setMissingModel('');
    onTouched();
    choiceTouched.current = true;
    if (!v) setServiceTier(undefined);
    providerTouched.current = true;
    setProvidersError('');
    let effort = esforco;
    if (!esforcosDoModelo(v).includes(esforco)) effort = '';
    desired.current = { model: v, effort };
    setModelo(v);
    setEsforco(effort);
  };
  const chooseEffort = (v: string) => {
    if (v && effortByModel && !modelo && effortModel) chooseModel(effortModel);
    onTouched();
    choiceTouched.current = true;
    providerTouched.current = true;
    setProvidersError('');
    desired.current = { ...desired.current, effort: v };
    setEsforco(v);
  };
  const chooseHeadless = (v: boolean) => { onTouched(); setHeadlessPick(v); };
  const choosePermission = (value: string) => {
    onTouched();
    permissionTouched.current = true;
    setPermissao(value);
  };
  const chooseConfig = (v: string) => {
    onTouched();
    providerTouched.current = true;
    setProvidersError('');
    accountTouched.current = true;
    setAccountChosen(true);
    setForcedPath('');
    // A escolhida à mão a 95% ou mais também sai para a de mais folga; a linha deixa abrir nela.
    const target = provider === 'claude' && !engine ? contaComFolga(v, configs, cotas) : null;
    setSwitchedFrom(target ? v : '');
    setSelectedConfig(target ?? v);
  };
  const forceSwitched = () => {
    accountTouched.current = true;
    setAccountChosen(true);
    setSelectedConfig(switchedFrom);
    setSwitchedFrom('');
    setForcedPath(switchedFrom);
  };
  const undoForce = () => {
    setForcedPath('');
    const target = contaComFolga(selectedConfig, configs, cotas);
    if (!target || !selectedConfig) return;
    setSwitchedFrom(selectedConfig);
    setSelectedConfig(target);
  };
  const chooseAgyAccount = (value: string) => {
    onTouched();
    providerTouched.current = true;
    setProvidersError('');
    setAgyPick(value);
  };
  const chooseCodexAccount = (value: string) => {
    onTouched();
    providerTouched.current = true;
    setProvidersError('');
    codexGeneration.current++;
    archiveGeneration.current++;
    setRetomando(false);
    setRetomavel('');
    setError('');
    setCodexProgress('');
    setCodexAccount(value);
  };

  const handleResume = async (id = retomavel) => {
    const entry = retomaveis.find((candidate) => candidate.session_id === id);
    if (!entry || !active || retomando) return;
    const generation = archiveGeneration.current;
    const codexGenerationAtStart = codexGeneration.current;
    const target = active;
    setRetomando(true);
    setError('');
    try {
      setCodexProgress(m.codex_ui_abrindo_sessao());
      const session = await resumeArchivedConversation(entry.project, entry.session_id, null, null,
        'codex', entry.codex_account ?? codexAccount, target);
      if (!mounted.current || generation !== archiveGeneration.current || codexGenerationAtStart !== codexGeneration.current) return;
      // Na tela inicial não há o que substituir: empilha, senão o gesto de voltar fica sem destino.
      const href = `/s/${target.id}/${session.name}` as never;
      if (router.canGoBack?.() ?? true) router.replace(href);
      else router.push(href);
    } catch (cause: unknown) {
      if (mounted.current && generation === archiveGeneration.current && codexGenerationAtStart === codexGeneration.current) {
        setError(cause instanceof Error ? cause.message : m.criar_sessao_erro());
      }
    } finally {
      if (mounted.current && generation === archiveGeneration.current && codexGenerationAtStart === codexGeneration.current) {
        setRetomando(false);
        setCodexProgress('');
      }
    }
  };

  const destination = enabled ? (
    <View style={styles.field}>
      <Text style={styles.label}>{active.label}</Text>
      <View style={styles.pickerWrap}>
        <CwdPicker server={active} onPick={handlePick} selected={picked} repos={repos} />
      </View>
    </View>
  ) : null;

  const modelLabel = displayModel?.id === 'default' && !modelo ? m.criar_padrao() : displayModel?.name ?? (modelo || displayModel?.id || m.config_motores_modelo_padrao());
  const modelContext = displayModel?.context ?? (displayModel?.context_length ? ctxWindow(displayModel.context_length).toUpperCase() : '');
  const chipLabel = retomavel ? m.criar_retomar() : [modelLabel, modelContext].filter(Boolean).join(' · ');
  const noProject = picked === NO_PROJECT_CWD;
  const folderLabel = noProject ? m.native_new_chat_no_project() : picked ? basename(picked) : m.native_new_chat_folder();
  const folderRef = useRef<View>(null);
  // A dica da Nova pasta aponta a pasta do título: o botão mora no menu que ela abre, numa camada acima do balão.
  // Com a lista de sessões na frente, o título da pasta fica montado mas escondido: a dica não aponta para ele.
  const folderTour = useTourAnchor(layout === 'conversation' && home?.mode !== 'sessions' ? 'create-folder' : null);
  const setFolderRef = useCallback((view: View | null) => { folderRef.current = view; folderTour.ref(view); }, [folderTour.ref]);
  const branchRef = useRef<View>(null);
  // Branch nova sem nome digitado leva o nome final da sessão, que só existe ao criar.
  // A pasta escolhida pode já ser uma worktree que existe: a pílula diz isso, não "atual".
  const pickedWorktree = !worktree && picked ? repos.flatMap((r) => r.worktrees).find((w) => samePath(w.path, picked)) : undefined;
  const pickedRepo = (picked && folderRepo?.path === picked ? folderRepo.repo : undefined)
    ?? (picked ? repos.flatMap((r) => r.worktrees).find((w) => samePath(w.path, picked))?.repo : undefined);
  const branchLabel = pickedWorktree ? m.worktree_menu_pill_existente({ nome: basename(pickedWorktree.path) })
    : !worktree ? m.native_create_checkout_current()
    : !worktree.new_branch ? m.worktree_menu_pill_nova({ branch: worktree.branch })
    : m.worktree_menu_pill_nova({ branch: worktree.branch || m.worktree_menu_nome_sessao() });
  // Na pílula, a cópia nova diz de onde parte; antes de a base chegar, só que é uma cópia.
  const placeBranch = worktree ? (worktree.new_branch ? baseLabel(worktree.base ?? '', mainBase) : worktree.branch) : '';
  const placeLabel = worktree ? (placeBranch ? m.new_chat_pill_copy({ branch: placeBranch }) : m.native_new_chat_place_new())
    : pickedWorktree ? branchLabel : m.native_new_chat_place_here();
  // O painel desmonta ao fechar e leva junto a releitura depois do fetch; a base padrão ainda precisa acompanhar a remota.
  const newWorktree = !!worktree?.new_branch;
  const gitFolder = pickedRepo ?? picked;
  useEffect(() => {
    if (branchOpen || !newWorktree || !gitFolder || basePicked.current) return;
    let live = true;
    const reread = () => getFolderBranchesForServer(active, gitFolder);
    folderGitActionForServer(active, gitFolder, 'fetch').catch((cause: unknown) => console.warn('new_chat_folder_fetch_failed', cause)).then(reread)
      .then((r) => {
        if (live) setMainBase(r.main_base ?? null);
        const base = freshBase(r);
        // O aviso dos commits de fora mora no painel: fechado, a base só muda se nada ficar de fora.
        if (live && !basePicked.current && !commitsLeftOut(r, base)) setWorktree((v) => (v?.new_branch ? { ...v, base } : v));
      })
      // Sem leitura, fica a base que a tela já mostrou.
      .catch(() => {});
    return () => { live = false; };
  }, [branchOpen, newWorktree, gitFolder, active.id]);

  const on = (yes: boolean) => (yes ? 'on' : 'off') as 'on' | 'off';

  const terminalOnly = m.nova_conversa_so_terminal({ provider: providerName(provider) });
  // A mesma escolha vira pílula na conversa nova e linha no formulário completo.
  const terminalChoice: Choice = {
    icon: 'SquareTerminal',
    label: canHeadless && modeUnknown && !agyExtra ? m.comum_carregando() : sessionHeadless ? m.criar_modo_exec_headless() : m.criar_modo_exec_tmux(),
    aria: m.criar_modo_exec(),
    menuTitle: agyLocked ? m.mobile_antigravity_extra_headless_only() : canHeadless ? m.criar_modo_exec() : terminalOnly,
    actions: [
      {
        id: 'headless', title: m.criar_modo_exec_headless(), state: on(agyExtra || (canHeadless && !modeUnknown && headless)), attributes: { disabled: !canHeadless },
        subtitle: !canHeadless ? terminalOnly
          : provider === 'codex' ? m.criar_modo_exec_headless_resumo_codex() : m.criar_modo_exec_headless_resumo(),
      },
      {
        id: 'tmux', title: m.criar_modo_exec_tmux(), state: on(!agyExtra && (!canHeadless || (!modeUnknown && !headless))),
        attributes: { disabled: agyLocked },
        subtitle: agyLocked ? m.mobile_antigravity_extra_headless_only()
          : provider === 'codex' ? m.criar_modo_exec_tmux_resumo_codex() : m.criar_modo_exec_tmux_resumo(),
      },
    ],
    onAction: (id) => { if (canHeadless && !agyLocked) chooseHeadless(id === 'headless'); },
  };

  const janelaCheia = provider === 'claude' ? janelaEsgotada(cotaSelecionada) : null;
  // A janela que decide a troca (`contaComFolga`): a mais cheia de qualquer tipo, fora as que já viraram.
  const janelaMaisCheia = (path: string) => {
    const agora = Date.now() / 1000;
    const js = cotaDaConta(cotas, path)?.janelas.filter((j) => typeof j.pct === 'number' && isFinite(j.pct)
      && !(typeof j.reset_ts === 'number' && j.reset_ts <= agora)) ?? [];
    return js.reduce<(typeof js)[number] | undefined>((a, j) => (!a || j.pct > a.pct ? j : a), undefined);
  };
  const forcedWindow = provider === 'claude' && !engine && forceAccount && selectedConfig ? janelaMaisCheia(selectedConfig) : undefined;
  const textoJanela = (rotulo: string) => rotulo === '7d' ? m.cota_janela_7d() : rotulo === '5h' ? m.cota_janela_5h() : m.cota_janela_outra({ janela: rotulo });
  // Acima da pílula da conta: a que ficou de fora pela cota, com o botão para abrir nela, ou a forçada, com o desfazer.
  const accountNotice = (() => {
    if (provider !== 'claude' || engine) return null;
    const forced = forceAccount && !!selectedConfig;
    const from = forced ? selectedConfig : switchedFrom;
    const win = from ? janelaMaisCheia(from) : undefined;
    if (!from || !win) return null;
    const args = { conta: contaLabel(from), pct: String(Math.round(win.pct)), janela: textoJanela(win.rotulo) };
    return (
      <View style={styles.accountNote}>
        <Text style={styles.accountNoteText}>
          {forced ? m.new_chat_account_forced_note(args) : m.new_chat_account_force_note({ ...args, destino: contaLabel(selectedConfig ?? '') })}
        </Text>
        <Pressable accessibilityRole="button" hitSlop={8} onPress={forced ? undoForce : forceSwitched}>
          <Text style={styles.accountNoteAction}>{forced ? m.comum_desfazer() : m.new_chat_account_force_action({ conta: args.conta })}</Text>
        </Pressable>
      </View>
    );
  })();
  // Etiqueta da conta pela mesma chave da conta da lista: claude:<pasta>, codex:<home>.
  const activeAccounts = machineEntries.find((entry) => entry.id === active.id)?.accounts;
  const tagGlyph = (key: string) => {
    const tag: AccountBadge | undefined = activeAccounts?.[key];
    return tag ? <AccountGlyph icon={tag.icon} color={tagHex(tag.color) ?? theme.tokens.text.secondary} provider={provider} size={14} /> : undefined;
  };
  const accountChoice = ((): AccountChoice | null => {
    const now = Date.now() / 1000;
    if (provider === 'antigravity') {
      const aria = m.mobile_create_antigravity_account();
      if (agyLoading && !agyAccounts.length) return { pill: { icon: 'CircleUser', label: m.comum_carregando(), aria, disabled: true } };
      // Falha de carga já aparece nos avisos, e a criação segue na padrão.
      if (!agyAccounts.length) return null;
      return {
        pill: {
          icon: 'CircleUser',
          leading: contaAgy ? tagGlyph(contaAgy.credencial) : undefined,
          label: contaAgy ? antigravityAccountLabel(contaAgy) : m.criar_padrao(),
          aria,
        },
        accounts: agyAccounts.map((account) => ({
          id: account.id, title: antigravityAccountLabel(account), on: account.id === agyAccount, leading: tagGlyph(account.credencial),
          detail: antigravityLoginText(account.logado), ...accountQuota(cotas.find((quota) => quota.id === account.credencial), now),
        })),
        pick: chooseAgyAccount,
      };
    }
    if (provider !== 'claude' && provider !== 'codex') return null;
    if (proxyEngine) {
      const label = boundAccount ? [boundAccount.email || boundAccount.label, boundAccount.plan].filter(Boolean).join(' · ') : m.cliproxy_no_bound_account();
      return { pill: { icon: 'CircleUser', label, aria: m.cliproxy_bound_account(), disabled: true } };
    }
    const aria = provider === 'claude' ? m.comum_conta_claude() : m.native_create_codex_account();
    if (provider === 'claude' ? configsLoading : codexLoading) {
      return { pill: { icon: 'CircleUser', label: m.comum_carregando(), aria, disabled: true } };
    }
    // Falha de carga já aparece nos avisos; aqui fica só o vazio.
    if (provider === 'claude' ? !configs.length : !codexAccounts.length) {
      return (provider === 'claude' ? catalogError : codexError) ? null
        : { pill: { icon: 'CircleUser', label: m.native_new_chat_no_accounts(), aria, disabled: true } };
    }
    // O estado da cota mora na pílula da conta: esgotada mostra a janela cheia em cor de aviso, e o
    // motivo (ou a troca automática) vem no topo do menu, junto da cota de cada conta.
    const label = configs.find((c) => c.path === selectedConfig)?.label ?? m.criar_padrao();
    // A forçada mostra a janela que decidiu a troca; a cheia de antes pode já ter virado.
    const full = forcedWindow ?? (janelaCheia ? cotaSelecionada?.janelas.find((j) => j.rotulo === janelaCheia) : undefined);
    // Forçada: a linha abaixo da pílula já diz o uso; o "no limite" da janela que já virou a contradiria.
    const detail = forcedWindow ? '' : janelaCheia ? m.cota_conta_no_limite({ janela: janelaCheia })
      : switchedFrom ? m.new_chat_account_switched({ conta: contaLabel(switchedFrom) }) : '';
    const alert = !!janelaCheia || !!forcedWindow;
    return provider === 'claude' ? {
      pill: {
        icon: alert ? 'TriangleAlert' : switchedFrom ? 'ArrowLeftRight' : 'CircleUser',
        tone: alert ? 'warning' : switchedFrom ? 'accent' : undefined,
        // Aviso de cota ou troca vence a etiqueta: é estado que a pessoa precisa ver.
        leading: alert || switchedFrom ? undefined : tagGlyph(`claude:${selectedConfig}`),
        label: full ? `${label} · ${full.rotulo} ${Math.round(full.pct)}%` : label,
        aria: detail ? `${aria} (${detail})` : aria,
      },
      note: detail,
      accounts: configs.map((c) => ({
        id: c.path, title: c.label, on: c.path === selectedConfig, leading: tagGlyph(`claude:${c.path}`), current: c.active,
        ...accountQuota(cotaDaConta(cotas, c.path), now),
      })),
      pick: chooseConfig,
    } : {
      pill: {
        icon: 'CircleUser',
        leading: contaCodex ? tagGlyph(`codex:${contaCodex.home}`) : undefined,
        label: contaCodex?.name ?? m.criar_padrao(),
        aria,
      },
      accounts: codexAccounts.map((account) => ({
        id: account.id, title: account.name, on: account.id === codexAccount, leading: tagGlyph(`codex:${account.home}`),
        detail: account.auth.status === 'connected'
          ? (account.auth.email ?? m.codex_ui_account())
          : account.auth.status === 'disconnected' ? m.contas_nao_conectada() : m.codex_ui_unknown(),
        ...accountQuota(cotas.find((quota) => quota.id === account.credential_id), now),
      })),
      pick: chooseCodexAccount,
    };
  })();
  // A dica do tour aponta a escolha da conta do Google quando ela já pode ser tocada.
  const agyAnchor = provider === 'antigravity' && agyAccounts.length > 1 && accountChoice && !accountChoice.pill.disabled ? 'create-agy-account' : null;
  const accountRef = useRef<View>(null);
  const openAccounts = () => { Keyboard.dismiss(); setAccountOpen(true); };
  const accountPill = !accountChoice ? null : provider === 'antigravity'
    ? <TourAnchor id={agyAnchor} style={styles.pillAnchor}><QuietPill ref={accountRef} {...accountChoice.pill} onPress={openAccounts} /></TourAnchor>
    : <QuietPill ref={accountRef} {...accountChoice.pill} onPress={openAccounts} />;
  const accountPanel = <ChoiceSheet open={accountOpen && !!accountChoice?.accounts} anchor={layout === 'conversation' ? undefined : accountRef.current}
    label={accountChoice?.pill.aria ?? ''} onClose={() => setAccountOpen(false)}>
    {accountChoice?.accounts ? <AccountMenu provider={provider} accounts={accountChoice.accounts} note={accountChoice.note} onPick={(id) => {
      const same = accountChoice.accounts?.some((account) => account.on && account.id === id);
      accountChoice.pick?.(id);
      leaveAccounts(same ? 0 : ACCOUNT_LIGHT_MS);
    }} /> : null}
  </ChoiceSheet>;
  // Leitura nova falhou e ficaram os números da anterior: sem o motivo, eles pareceriam atuais.
  // No aceite de par só bloqueio real aparece; o motivo da leitura antiga fica de fora.
  const cotaAntiga = layout === 'pair' ? '' : motivoCotaAntiga(cotaSelecionada);
  // Conta com a janela em 100% não responde: o aviso diz isso em cor de alerta, além dos números.
  const quotaNotice = proxyEngine ? (boundAccount ? <Text style={styles.hint}>
    {[resumoCota(proxyQuota) || m.conta_cota_sem_leitura(), layout === 'pair' ? '' : motivoCotaAntiga(proxyQuota)].filter(Boolean).join(' · ')}
  </Text> : null)
    : provider === 'claude' && cotaSelecionada ? (
    <Text style={[styles.hint, janelaCheia ? styles.hintAlerta : null]} accessibilityRole={janelaCheia ? 'alert' : undefined}>
      {janelaCheia ? `${m.cota_conta_no_limite({ janela: janelaCheia })} ` : ''}
      {resumoCota(cotaSelecionada, Date.now() / 1000) ||
        `${m.cota_sem_cota()} ${
          cotaSelecionada.estado === 'indisponivel'
            ? (cotaParada(cotaSelecionada) ? m.cota_conta_parada() : '')
            : m.cota_precisa_entrar()
        }`.trim()}
      {cotaAntiga ? ` · ${cotaAntiga}` : ''}
    </Text>
  ) : null;

  const notices = (
    <View style={styles.field}>
      {/* Na conversa nova o aviso fica sob a pasta do título. */}
      {layout === 'form' && hasSameFolder ? <Text style={styles.hint}>{m.criar_ja_existe()}</Text> : null}
      {picked && !codexReady ? (
        codexError ? <Text style={styles.error} accessibilityRole="alert">{codexError}</Text>
          : <Text style={styles.hint}>{codexLoading ? m.comum_carregando() : m.contas_nao_conectada()}</Text>
      ) : null}
      {picked && provider === 'antigravity' && !agyReady ? (
        !agyInstalled ? <Text style={styles.error} accessibilityRole="alert">{m.erro_agy_ausente()}</Text>
          : <Text style={styles.hint}>{agyLoading || !agyAccount ? m.comum_carregando() : m.mobile_antigravity_sign_in_first()}</Text>
      ) : null}
      {provider === 'antigravity' && agyError ? <View>
        <Text style={styles.error} accessibilityRole="alert">{agyError}</Text>
        <Pressable accessibilityRole="button" onPress={() => setAgyTry((n) => n + 1)}>
          <Text style={styles.hint}>{m.native_retry()}</Text>
        </Pressable>
      </View> : null}
      {provider === 'antigravity' && contaAgy?.padrao && contaAgy.logado !== false && !contaAgy.termos_aceitos
        ? <Text style={styles.hint}>{m.mobile_antigravity_terms_create_hint()}</Text> : null}
      {agyExtra ? <AgyExtraHint /> : null}
      {projectWarning ? <Text style={styles.error} accessibilityRole="alert">{projectWarning}</Text> : null}
      {error ? <Text style={styles.error} accessibilityRole="alert">{error}</Text> : null}
      {catalogError ? <Text style={styles.error} accessibilityRole="alert">{catalogError}</Text> : null}
      {canHeadless && modeUnknown && modeRead.state === 'error' ? <View>
        <Text style={styles.error} accessibilityRole="alert">{modeRead.error}</Text>
        <Pressable accessibilityRole="button" onPress={() => setModeTry((n) => n + 1)}>
          <Text style={styles.hint}>{m.native_retry()}</Text>
        </Pressable>
      </View> : null}
      {defaultsError ? <View>
        <Text style={styles.error} accessibilityRole="alert">{m.native_create_default_failed({ erro: defaultsError })}</Text>
        <Pressable accessibilityRole="button" onPress={() => setDefaultsTry((n) => n + 1)}>
          <Text style={styles.hint}>{m.native_retry()}</Text>
        </Pressable>
      </View> : null}
      {providersError ? <Text style={styles.error} accessibilityRole="alert">{providersError}</Text> : null}
      {!retomavel && listaReduzida ? <Text style={styles.hint}>{m.criar_lista_reduzida()}</Text> : null}
      {bindingBlocked ? <Text style={styles.error} accessibilityRole="alert">
        {engineConfig?.cliproxy_binding_error || engineConfig?.cliproxy_error || m.cliproxy_choose_connected_account()}
      </Text> : null}
      {!retomavel && !bindingBlocked && engineConfig?.cliproxy_warning ? <Text style={styles.hint} accessibilityRole="alert">{engineConfig.cliproxy_warning}</Text> : null}
      {!retomavel && !bindingBlocked && missingModel && !erroModelos ? <Text style={styles.hint} accessibilityRole="alert">{m.mobile_picker_model_missing({ model: missingModel })}</Text> : null}
      {!retomavel && !bindingBlocked && erroModelos ? <Text style={styles.hint} accessibilityRole="alert">
        {boundAccount || modelos.length ? erroModelos : m.criar_abre_padrao({ erro: erroModelos } as any)}
      </Text> : null}
      {contextBusy ? <Text style={styles.hint} accessibilityLiveRegion="polite">{m.comum_carregando()}</Text> : null}
      {!contextOpen && context.error ? <Text style={styles.error} accessibilityRole="alert">{context.error}</Text> : null}
      {retomavel ? <Text style={styles.hint}>{m.nova_conversa_retomada_selecionada()}</Text> : null}
      {provider === 'codex' && retomando && codexProgress ? <Text style={styles.hint} accessibilityLiveRegion="polite">{codexProgress}</Text> : null}
    </View>
  );

  const nameField = !retomavel ? (
    <View style={styles.field}>
      <Text style={styles.label}>{m.comum_nome()}</Text>
      <TextInput
        style={styles.input}
        value={name}
        onChangeText={(v) => { onTouched(); setName(v); }}
        placeholder={m.criar_nome_placeholder()}
        accessibilityLabel={m.comum_nome()}
        autoCapitalize="none"
        autoCorrect={false}
        placeholderTextColor={theme.tokens.text.muted}
      />
      <Text style={styles.hintSm}>{m.nova_conversa_nome_automatico()}</Text>
    </View>
  ) : null;
  const codexContextField = provider === 'codex' ? <CodexContextControl control={context} /> : null;
  const engineOptions = provider === 'claude' && Object.keys(motores).length
    ? [{ value: '', label: m.criar_claude_sua_conta() }, ...Object.entries(motores).map(([k, v]) => ({ value: k, label: (v as any).label ?? k, hint: (v as any).model }))] : [];
  const chooseEngine = (v: string) => { onTouched(); choiceTouched.current = false; awaitedModel.current = ''; setMissingModel(''); seededEngine.current = ''; setSeedPending(false); setEngine(v); };
  const engineField = engineOptions.length ? (
    <View style={styles.field}>
      <Text style={styles.label}>{m.comum_motor()}</Text>
      <PanelSelect
        value={engine}
        options={engineOptions}
        onChange={chooseEngine}
      />
    </View>
  ) : null;
  const permissionModesOf = provider === 'claude' ? CLAUDE_PERMISSION_MODES : provider === 'kimi' ? KIMI_OPEN_PERMISSION_MODES : provider === 'antigravity' || provider === 'opencode' ? agyModes : null;
  const permissionValue = permissionModesOf === agyModes ? agyPermission : permissao;
  const noMode: ModeTile = { id: '', label: permissionModesOf === agyModes ? agyDefaultLabel : m.criar_padrao(), icon: 'CircleUser' };
  const permissionChoice: PermissionChoice | null = permissionModesOf && {
    value: permissionValue, current: permissionValue ? permissionLabel(permissionValue, provider) : noMode.label, onPick: choosePermission,
    modes: [provider === 'claude' ? { ...noMode, label: m.permission_account_default(), hint: m.permission_account_default_hint() } : noMode, ...permissionTiles(permissionModesOf, provider)],
  };
  const subagentField = provider === 'claude' && !engine && modelos.length > 0 && (
    <View style={styles.field}>
      <Text style={styles.label}>{m.criar_subagente()}</Text>
      <PanelSelect
        value={subagente}
        options={[{ value: '', label: m.criar_subagente_padrao() }, ...modelos.filter((md) => md.id !== 'default').map((md) => ({ value: valorModelo(md), label: md.name ?? md.id }))]}
        onChange={(v) => setSubagente(v)}
      />
      <Text style={styles.hintSm}>{m.criar_subagente_ajuda()}</Text>
    </View>
  );
  const resumeField = (
    <>
      {provider === 'codex' && retomaveis.length ? (
        <View style={styles.field}>
          <Text style={styles.label}>{m.criar_retomar()}</Text>
          <PanelSelect
            value={retomavel}
            options={[{ value: '', label: m.criar_retomar_escolha() }, ...retomaveis.map((entry) => ({ value: entry.session_id, label: contextRefsPlainText(entry.ultima || entry.preview || '') || entry.session_id }))]}
            onChange={setRetomavel}
          />
          <Pressable
            onPress={() => void handleResume()}
            disabled={!retomavel || retomando || !codexReady}
            style={[styles.ghostButton, (!retomavel || retomando || !codexReady) && styles.primaryDis]}
          >
            <Text style={styles.ghostTxt}>{retomando ? m.criar_criando() : m.criar_retomar_acao()}</Text>
          </Pressable>
        </View>
      ) : null}

      {provider === 'codex' && retomando && codexProgress ? (
        <View style={styles.rowCenter}>
          <ActivityIndicator />
          <Text style={[styles.hint, { flex: 1 }]} accessibilityLiveRegion="polite">{codexProgress}</Text>
        </View>
      ) : null}
    </>
  );

  const options = (
    <>
      {picked ? <Text style={styles.pickedPath}>{picked}</Text> : null}
      {quotaNotice}
      {/* No aceite o nome é o do pedido e retomar não aceitaria o par: os dois ficam de fora. */}
      {layout !== 'pair' ? nameField : null}
      {codexContextField}
      {subagentField}
      {layout !== 'pair' ? resumeField : null}
      {defaultsUsable ? <SpreadDefaults control={defaultChecks} disabled={creating} /> : null}
    </>
  );

  const chooseSpeed = async (tier: Tier) => {
    if (!fastAvailable || (tier === 'ultrafast' && !ultrafastAvailable)) return;
    if (tier !== 'default' && provider === 'codex' && !modelo && codexFastModel) chooseModel(valorModelo(codexFastModel));
    setServiceTier(tier === 'default' ? undefined : tier);
  };

  // Mesmo seletor de branch/worktree nas duas apresentações: linha no formulário, pílula acima da caixa na conversa nova.
  const branchPicker = picked && !noProject ? <BranchPicker server={active} cwd={pickedRepo ?? picked} worktreePath={pickedRepo && pickedRepo !== picked ? picked : undefined}
                              provider={provider} sessionName={layout === 'pair' ? pairBranch : name.trim() || basename(picked)}
                              value={worktree} onChange={onWorktree} basePicked={basePicked} onTouched={onTouched}
                              onPickFolder={(path, repo) => {
                                // A pasta muda dentro do mesmo repositório: a base que a pessoa escolheu continua.
                                const base = basePicked.current;
                                setFolderRepo(repo ? { path, repo } : null);
                                void pickByHand(path);
                                basePicked.current = base;
                              }}
                              onTakenChange={setBranchTaken} onMainBase={setMainBase} onDone={() => setBranchOpen(false)} /> : null;
  const focusBranchAnchor = () => { if (branchRef.current) AccessibilityInfo.sendAccessibilityEvent(branchRef.current, 'focus'); };
  const openBranch = () => { Keyboard.dismiss(); setBranchOpen(true); };
  const branchPanel = (
    <ChoiceSheet open={branchOpen && !!branchPicker} anchor={layout === 'conversation' ? undefined : branchRef.current} label={m.native_create_checkout_branch()}
      onClose={() => setBranchOpen(false)} onDismissed={focusBranchAnchor}>{branchPicker}</ChoiceSheet>
  );
  // Pelo id: com uma folha aberta, `active` pode ser o objeto de antes da troca de rota.
  const machineView = (sv: Server) => machineEntries[machines.findIndex(({ id }) => id === sv.id)];
  // As pastas são lidas desta máquina, mesmo quando a sessão vai nascer em outra.
  const folderMenu = (leave: Leave) => <CwdPicker server={active} onPick={pickByHand} selected={picked} autoSelect={false} onDone={leave} onStay={leave.cancel}
    machine={{ name: machineView(active).label, icon: machineView(active).icon }} repos={repos} />;
  const openFolderMenu = () => { Keyboard.dismiss(); setFolderOpen(true); };
  const folderPanel = layout === 'conversation' ? null : (
    <ChoiceSheet open={folderOpen} anchor={folderRef.current} label={m.native_new_chat_folder()} onClose={() => setFolderOpen(false)}
      onDismissed={() => { if (folderRef.current) AccessibilityInfo.sendAccessibilityEvent(folderRef.current, 'focus'); }}>{folderMenu(leaveFolder)}</ChoiceSheet>
  );
  // A oferta vale para a pasta escolhida agora e para uma máquina que segue na lista do app.
  const ruleServer = ruleOffer && ruleOffer.cwd === picked ? machines.find((sv) => sv.id === ruleOffer.serverId) ?? null : null;
  const ruleLabel = ruleServer ? machineView(ruleServer).label : '';
  // A carga marcada vale só sem conta ou motor escolhidos aqui, que não vão a outra máquina: escolhê-los volta para esta.
  const localChoice = accountTouched.current || !!engine;
  const elsewhere = ruleTaken && ruleOffer && ruleServer && (ruleOffer.project !== null || !localChoice) ? { server: ruleOffer.server, at: ruleServer } : null;
  // Voltar a esta máquina depois do clique só desfaz a oferta; outra troca a máquina e descarta a oferta.
  const pickShownMachine = (id: string) => {
    if (id === active.id) { if (ruleTaken) machinePicked.current = true; setRuleTaken(false); } else if (id !== elsewhere?.at.id) onPickMachine(id);
  };
  // Escolha da pessoa: a sugestão de máquina que chega depois não desfaz o clique.
  const ruleLine = ruleServer && ruleOffer ? (
    <View style={styles.ruleLine}>
      <Text style={styles.ruleText}>{ruleOffer.project === null ? m.native_new_chat_machine_suggested({ motivo: ruleOffer.text })
        : m.native_placement_rule_offer({ projeto: ruleOffer.project, maquina: ruleLabel })}</Text>
      {!ruleTaken ? (
        <Pressable onPress={() => { onTouched(); setRuleTaken(true); }} disabled={creating} hitSlop={LINK_SLOP} accessibilityRole="button"
          accessibilityState={{ disabled: creating }}>
          <Text style={styles.headingLink}>{m.native_placement_rule_open({ maquina: ruleLabel })}</Text>
        </Pressable>
      ) : null}
    </View>
  ) : null;
  pickShown.current = pickShownMachine;
  const shownMachine = machineView(elsewhere?.at ?? active);
  useEffect(() => { onShownMachine(shownMachine.id); }, [onShownMachine, shownMachine.id]);
  // A máquina fica sob o título da conversa nova ("em notebook"), com a folha das máquinas e as contas de cada uma.
  const machinePill = (
    <QuietPill label={shownMachine.label} shown={m.native_new_chat_on_machine({ maquina: shownMachine.label })}
      leading={<ChoiceIcon icon={shownMachine.icon} color={shownMachine.color} size={22} />}
      aria={m.native_new_chat_machine()} onPress={() => onOpenMachines()} size="lg" />
  );
  const machineRef = useRef<View>(null);

  // Atalho, não essencial: sem lista ainda (carregando, falha) a linha só não aparece. Só as pastas
  // mudam o resultado, então a lista ao vivo não redesenha a tela a cada evento.
  const lastCwds = useSessions(useShallow((s) => recentCwds(listedRows(s.byServerRecord?.[active.id]), Infinity)));
  const worktreeCwds = useSessions(useShallow((s) => recentWorktreeCwds(listedRows(s.byServerRecord?.[active.id]))));
  const recents = active.invite ? [] : recentProjects(lastCwds, repos, picked, 3, worktreeCwds);
  const pickRecent = (path: string) => {
    void pickByHand(path);
    // A pasta do aceite de par não vira a pasta de abertura da nova sessão.
    if (layout === 'pair') return;
    const generation = pickGeneration.current;
    const current = () => mounted.current && generation === pickGeneration.current;
    // Como a escolha no painel, a pasta fica lembrada com a raiz dela; sem raiz conhecida vale só a escolha.
    getRootsForServer(active).then((roots) => {
      const root = pickFolderRoot(roots, path);
      if (!root || !current()) return;
      try { rememberProject(active.id, { root, cwd: path }); }
      catch { setProjectWarning(m.criar_projeto_salvar_erro()); }
    }, () => { if (current()) setProjectWarning(m.criar_projeto_salvar_erro()); });
  };
  const recentLine = recents.length ? (
    <View style={[styles.recents, layout === 'pair' && styles.recentsPair]}>
      <Text style={styles.recentsLabel}>{m.native_new_chat_recents()}</Text>
      <View style={styles.recentGrid}>
        {recents.map((path) => (
          <Pressable key={path} onPress={() => pickRecent(path)} style={styles.recentItem}
            accessibilityRole="button" accessibilityLabel={m.native_new_chat_recent_aria({ path })}>
            <Icon name="Folder" size={20} color={theme.tokens.accent.base} />
            {/* Uma linha que encolhe a fonte antes de cortar: nome de pasta não quebra no meio da palavra. */}
            <Text style={styles.recentName} numberOfLines={1} adjustsFontSizeToFit minimumFontScale={theme.base.text.xxxs / theme.base.text.xs} ellipsizeMode="middle">{basename(path)}</Text>
          </Pressable>
        ))}
      </View>
    </View>
  ) : layout === 'conversation' ? <FirstChatTutorial serverId={active.id} /> : null;

  const blocked = contextBusy || retomando || !!retomavel || (!!picked && !codexReady);
  const branchBlocked = !!(worktree?.new_branch && branchTaken);
  const canCreate = !!body && !blocked && !creating && !branchBlocked;
  // Sem primeira mensagem: cria e abre a conversa vazia, como o formulário do PWA. O nome escolhido vale
  // para a mesma pasta e nome digitado: repetir depois de uma falha de rede não abre uma segunda sessão.
  const createInFlight = useRef(false);
  const attemptName = useRef<{ key: string; name: string; known: boolean } | null>(null);
  const createSession = async () => {
    if (!body || !canCreate || createInFlight.current) return;
    // "Abrir na <máquina>": o servidor desta tela traduz a pasta e encaminha; nome livre, conversa e conferência são de lá.
    const born = elsewhere?.at ?? active;
    createInFlight.current = true;
    setCreating(true);
    setError('');
    const key = `${body.cwd}\n${name.trim()}`;
    const typed = name.trim();
    const previous = attemptName.current;
    const retry = previous?.key === key;
    // Antes do POST: renovação atrasada subiria outra reserva depois da adoção. O nome da reserva já
    // está guardado para ela no servidor.
    // A reserva é desta máquina: encaminhada, a sessão nasce fria lá.
    const ticket = elsewhere ? null : takePrewarm();
    let chosen = retry ? previous : typed ? { name: typed, known: true }
      : ticket ? { name: ticket.name, known: true } : await autoSessionName(born, body.cwd);
    // Quem cancelou já saiu: a sessão nasceu e fica na lista, sem puxar a pessoa de volta.
    const open = (session: string) => {
      resetCreatedChat(born.id, session);
      onCreated?.(born.id, session);
      if (mounted.current) router.replace(`/s/${born.id}/${session}` as never);
    };
    try {
      for (let first = true; ; first = false) {
        attemptName.current = { key, ...chosen };
        try {
          const asked = { ...body, name: chosen.name,
            // Só com o nome da reserva: o digitado, a repetição ou o próximo automático vão sem ela.
            ...(ticket && ticket.name === chosen.name ? { prewarm: ticket.id } : {}),
            ...(body.new_branch && !body.branch?.trim() ? { branch: sanitizeSessionName(chosen.name) } : {}) };
          const session = await createSessionForServer(active, elsewhere ? placementElsewhereBody(asked, elsewhere.server) : asked);
          recordOpenCodeModel(body.provider, body.model);
          open(session.name);
          return;
        } catch (cause: unknown) {
          // Nome automático em uso (lista fora do ar, ou outra tela criou no meio): uma tentativa com o próximo.
          if (!typed && !retry && first && (cause as { code?: unknown } | null)?.code === 'erro_nome_em_uso') {
            chosen = await autoSessionName(born, body.cwd, [chosen.name]);
            continue;
          }
          throw cause;
        }
      }
    } catch (cause: unknown) {
      const finalName = chosen.name;
      // A resposta pode ter se perdido com a sessão já criada: a lista do servidor decide. Recusa
      // definitiva (4xx) não criou nada; 409 só conta como "nasceu" na repetição da mesma tentativa, e
      // no nome automático só se ele estava livre na lista: senão a sessão com esse nome pode ser outra.
      const status = (cause as { status?: unknown } | null)?.status;
      const lost = typeof status !== 'number' || status >= 500 || status === 408 || (status === 409 && retry && chosen.known);
      // Recusa respondida encerra a tentativa: o próximo toque escolhe o nome de novo, sem contar como repetição.
      if (!lost) attemptName.current = null;
      const exists = !lost ? false : await fetchSessionsForServer(born)
        .then((list) => list.some((session) => session.name === finalName), () => null);
      const empty = exists && await getHistory(finalName, 1, undefined, 8_000, born)
        .then((events) => events.length === 0, () => false);
      if (empty) open(finalName);
      else if (mounted.current) {
        reserve.current?.resume();
        setError(exists ? m.criar_sessao_recuperacao_nao_vazia({ nome: finalName }) : exists === null ? m.nova_conversa_criacao_incerta() : cause instanceof Error ? cause.message : m.criar_sessao_erro());
      }
    } finally {
      createInFlight.current = false;
      if (mounted.current) setCreating(false);
    }
  };

  const openCodeModels = useMemo(() => provider !== 'opencode' ? [] : [{ id: '', label: m.criar_padrao(), selected: !modelo },
    ...modelos.map((md) => openCodeModelRow(md, md.id === modelo))], [provider, modelos, modelo]);
  const otherAgents = useAgentModels(active, settingsOpen);
  const defaultModelName = defaultModel && defaultModel.id !== 'default' ? defaultModel.name ?? defaultModel.id : '';
  const engineName = catalogEngine ? engineConfig?.label ?? catalogEngine : undefined;
  const pickerRows = useMemo((): PickerRow[] => retomavel ? [] : [
    { agent: provider, id: '', label: m.criar_padrao(), hint: defaultModelName ? m.mobile_picker_default_now({ model: defaultModelName }) : m.mobile_picker_default_saved(), selected: !modelo },
    // No Claude, "default" é o recomendado da conta, e o "Padrão" de cima é o que está salvo na máquina.
    ...modelos.filter((md) => md.id !== 'default' || (provider === 'claude' && !catalogEngine)).map((md) => ({ agent: provider, id: pickerId(md), label: md.name || md.id, group: engineName ?? (md.provider_name || md.provider || (provider === 'opencode' ? md.id.split('/')[0] : undefined)),
      free: md.free, offer: md.offer, hint: md.desc || md.context || (md.context_length ? ctxWindow(md.context_length).toUpperCase() : undefined), selected: valorModelo(md) === modelo })),
  ], [retomavel, provider, modelos, modelo, defaultModelName, catalogEngine, engineName]);
  const pickModel = (row: PickerRow) => {
    if (row.agent === provider) {
      const own = modelos.find((md) => pickerId(md) === row.id);
      chooseModel(own ? valorModelo(own) : '');
      return;
    }
    // Modelo de outro agente, dos favoritos ou da busca: troca o agente, e a lista nova traz o modelo marcado.
    chooseProvider(row.agent as Provider);
    // O provedor escolhido no Claude não tem o catálogo da conta, de onde este modelo veio.
    if (row.agent === 'claude') setEngine('');
    choiceTouched.current = true;
    pickedElsewhere.current = true;
    awaitedModel.current = row.label;
    desired.current = { model: row.id, effort: '' };
  };
  const settingsEffort = { value: esforco, hidden: !!retomavel || provider === 'antigravity' || provider === 'kimi' || modelsLoading
      // Sem modelo escolhido, ou sem a lista, não dá para dizer que ele não tem níveis.
      || (!niveisEsforco.length && (!modelo || !!erroModelos)),
    items: niveisEsforco.map((lv) => ({ label: lv, selected: lv === esforco })),
    select: async (value: string) => chooseEffort(value), clear: () => chooseEffort('') };
  const settingsFast: FastView = { hidden: !!retomavel || !fastVisible, tier: speed, available: fastAvailable, ultrafast: ultrafastAvailable, choose: chooseSpeed };
  // Agente e modelo, esforço e o resto do menu da conversa nova, também no aceite de par.
  const providerChip = (
    <SessionSettingsControl leading={retomavel ? undefined : <ProviderGlyph provider={provider} size={16} inline />} onOpen={() => setSettingsOpen(true)}
      model={{ display: chipLabel }} effort={settingsEffort} fast={settingsFast}
      panel={(anchor) => <CreateModelPanel open={settingsOpen} onClose={() => setSettingsOpen(false)} anchor={layout === 'pair' ? anchor : undefined}
        provider={provider} onProvider={chooseProvider} probe={providerProbe} disabled={creating}
        rows={pickerRows} accounts={(settingsOpen && otherAgents?.data?.agents) || NO_AGENTS} othersLoading={!!active && !active.invite && otherAgents?.data === undefined && !otherAgents?.error} onPick={pickModel} loading={modelsLoading} othersError={otherAgents?.error ? m.criar_modelos_erro() : null} onRetryOthers={() => { if (active) void ensureAgentModels(active, true); }}
        error={erroModelos || (missingModel && m.mobile_picker_model_missing({ model: missingModel }))}
        effort={settingsEffort} fast={settingsFast}
        onRefresh={provider === 'claude' ? () => { refreshCatalog.current = true; setModelsTry((n) => n + 1); } : undefined}
        engines={engineOptions.map(({ value, label, ...it }) => ({ ...it, id: value, label, selected: value === engine, disabled: creating }))} onEngine={chooseEngine}
        defaults={defaultCheckShown ? <>
          <DefaultProblems control={defaultChecks} disabled={creating} />
          <DefaultCheck control={defaultChecks} providerLabel={providerName(provider)} disabled={creating || !defaultsUsable} />
        </> : null}
        permission={permissionChoice} extras={options} extrasNote={subagentField ? m.subagent_section() : undefined} extrasOpen={extrasOpen} onExtras={setExtrasOpen} />} />
  );

  if (layout === 'pair') {
    return (
      <View style={styles.pair}>
        <Text style={styles.label}>{m.company_inbox_new_folder()}</Text>
        {recentLine}
        <View ref={folderRef} collapsable={false} style={styles.pairFolder}>
          <Pressable onPress={openFolderMenu} style={styles.pairFolderMain} accessibilityRole="button"
            accessibilityLabel={`${m.native_new_chat_folder()}: ${picked ? folderLabel : m.company_inbox_new_no_folder()}`}
            accessibilityState={{ expanded: folderOpen }}>
            <Icon name="Folder" size={18} color={theme.tokens.accent.base} />
            <Text style={styles.pairFolderText} numberOfLines={1}>{picked ? folderLabel : m.company_inbox_new_no_folder()}</Text>
          </Pressable>
          {picked ? (
            <Pressable onPress={clearPick} hitSlop={8} style={styles.pairFolderIcon} accessibilityRole="button" accessibilityLabel={m.company_inbox_new_clear_folder()}>
              <Icon name="X" size={16} color={theme.tokens.text.muted} />
            </Pressable>
          ) : null}
          <Pressable onPress={openFolderMenu} hitSlop={8} style={styles.pairFolderIcon} accessibilityRole="button"
            accessible={false} importantForAccessibility="no-hide-descendants" accessibilityElementsHidden>
            <Icon name={folderOpen ? 'ChevronUp' : 'ChevronDown'} size={16} color={theme.tokens.text.muted} />
          </Pressable>
        </View>
        {error ? <Text style={styles.error} accessibilityRole="alert">{error}</Text> : null}
        <Text style={styles.label}>{m.company_inbox_new_how()}</Text>
        {notices}
        <View style={styles.pairPills}>
          {branchPicker ? <QuietPill ref={branchRef} icon="GitBranch" aria={m.native_create_checkout_branch()} label={placeLabel} onPress={openBranch} /> : null}
          {accountPill}
          <QuietPill {...terminalChoice} iconOnly tone={sessionHeadless ? undefined : 'accent'} />
        </View>
        <View style={styles.pairPills}>{providerChip}</View>
        {accountNotice}
        {quotaNotice}
        {folderPanel}
        {branchPanel}
        {accountPanel}
      </View>
    );
  }

  if (layout === 'form') {
    const modelActions = [{ id: '', title: m.criar_padrao(), state: on(!modelo) },
      ...modelos.filter((md) => md.id !== 'default').map((md) => ({ id: valorModelo(md), title: md.name ?? md.id, state: on(valorModelo(md) === modelo),
        subtitle: [md.provider, md.context ?? (md.context_length ? ctxWindow(md.context_length).toUpperCase() : '')].filter(Boolean).join(' · ') || undefined }))];
    const accountLabel = provider === 'claude' ? m.comum_conta_claude()
      : provider === 'antigravity' ? m.mobile_create_antigravity_account() : m.native_create_codex_account();
    return (
      <View style={styles.form}>
        <View style={styles.navbar}>
          <Pressable onPress={subscreen ? () => setSubscreen(null) : onClose} hitSlop={8} style={[styles.navSide, creating && styles.primaryDis]}
            disabled={creating} accessibilityState={{ disabled: creating }}
            accessibilityRole="button" accessibilityLabel={subscreen ? m.comum_voltar() : m.comum_cancelar()}>
            {subscreen ? <Icon name="ChevronLeft" size={22} color={theme.tokens.accent.base} /> : <Text style={styles.navAction}>{m.comum_cancelar()}</Text>}
          </Pressable>
          <Text style={styles.navTitle} accessibilityRole="header" numberOfLines={1}>{subscreen ? m.composer_modelo() : m.sessao_nova()}</Text>
          {subscreen ? <View style={styles.navSide} /> : (
            <Pressable onPress={() => void createSession()} disabled={!canCreate} hitSlop={8} style={[styles.navSide, styles.navRight]}
              accessibilityRole="button" accessibilityLabel={m.criar_criar()} accessibilityState={{ disabled: !canCreate, busy: creating }}>
              {creating ? <ActivityIndicator /> : <Text style={[styles.navAction, styles.navStrong, !canCreate && styles.primaryDis]}>{m.criar_criar()}</Text>}
            </Pressable>
          )}
        </View>
        {subscreen ? (
          <View style={styles.subscreen}>
            <OpenCodeModelList style={styles.form} items={openCodeModels} onPick={(id, settled) => { chooseModel(id); if (settled) setSubscreen(null); }} />
          </View>
        ) : (
          <ScrollView contentContainerStyle={styles.formScroll} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">
            {/* No topo: o Criar fica no cabeçalho e a falha dele precisa aparecer sem rolar. */}
            {notices}
            <RowGroup>
              <SettingRow ref={machineRef} icon="Monitor" label={m.native_new_chat_machine()} value={elsewhere ? elsewhere.at.label : active.label}
                onPress={() => onOpenMachines(machineRef.current)} />
              <SettingRow ref={folderRef} icon="Folder" label={m.native_new_chat_folder()} detail={picked ?? undefined}
                value={picked ? folderLabel : m.criar_escolher_pasta()} onPress={openFolderMenu} />
              {picked && !noProject ? <SettingRow ref={branchRef} icon="GitBranch" label={m.native_create_checkout_branch()} value={branchLabel}
                onPress={openBranch} /> : null}
            </RowGroup>
            {ruleLine}
            {initialPrompt ? <View style={[styles.group, styles.prompt]}>
              <Text style={styles.hint}>{promptLabel}</Text>
              <Text selectable style={styles.promptText}>{initialPrompt}</Text>
            </View> : null}
            {/* Todos os agentes à vista, como o seletor do PC: um menu preso à linha cortava os de baixo. */}
            <ProviderTrack value={provider} onChange={chooseProvider} probe={providerProbe} disabled={creating} />
            <RowGroup>
              {accountChoice ? <TourAnchor id={agyAnchor}>
                <SettingRow ref={accountRef} icon={accountChoice.pill.icon ?? 'CircleUser'} label={accountLabel} value={accountChoice.pill.label}
                  tone={accountChoice.pill.tone} disabled={accountChoice.pill.disabled} onPress={openAccounts} />
              </TourAnchor> : null}
              {!retomavel ? <SettingRow icon="Sparkles" label={m.composer_modelo()} disabled={modelsLoading}
                value={modelsLoading ? m.comum_carregando() : chipLabel} actions={provider === 'opencode' ? undefined : modelActions} onAction={chooseModel}
                onPress={() => setSubscreen('model')} /> : null}
              {!retomavel && niveisEsforco.length ? <SettingRow icon="Gauge" label={m.composer_esforco()} value={esforco || m.criar_padrao()}
                actions={[{ id: '', title: m.criar_padrao(), state: on(!esforco) }, ...niveisEsforco.map((lv) => ({ id: lv, title: lv, state: on(lv === esforco) }))]}
                onAction={chooseEffort} /> : null}
              {provider === 'claude' ? <SettingRow icon="ShieldCheck" label={m.criar_permissao()} value={permissao || m.criar_padrao()}
                actions={[{ id: '', title: m.criar_permissao_padrao(), state: on(!permissao) }, ...CLAUDE_PERMISSION_MODES.map((n) => ({ id: n, title: n, state: on(n === permissao) }))]}
                onAction={choosePermission} /> : null}
              {provider === 'kimi' ? <SettingRow icon="ShieldCheck" label={m.criar_permissao()} value={permissao ? permissionLabel(permissao, 'kimi') : m.criar_padrao()}
                actions={[{ id: '', title: m.criar_padrao(), state: on(!permissao) }, ...KIMI_OPEN_PERMISSION_MODES.map((n) => ({ id: n, title: permissionLabel(n, 'kimi'), state: on(n === permissao) }))]}
                onAction={choosePermission} /> : null}
              {provider === 'antigravity' || provider === 'opencode' ? <SettingRow icon="ShieldCheck" label={m.criar_permissao()} value={agyPermission ? permissionLabel(agyPermission) : agyDefaultLabel}
                actions={[{ id: '', title: agyDefaultLabel, state: on(!agyPermission) }, ...agyModes.map((n) => ({ id: n, title: permissionLabel(n), state: on(n === agyPermission) }))]}
                onAction={choosePermission} /> : null}
              <SettingRow icon="SquareTerminal" label={m.criar_modo_exec()} value={terminalChoice.label} actions={terminalChoice.actions}
                menuTitle={terminalChoice.menuTitle} onAction={terminalChoice.onAction} />
            </RowGroup>
            {nameField}
            {quotaNotice}
            {accountNotice}
            <Pressable accessibilityRole="button" accessibilityState={{ expanded: extrasOpen }}
              onPress={() => setExtrasOpen((value) => !value)} style={styles.more}>
              <Text style={styles.hint}>{m.criar_mais_opcoes()}</Text>
            </Pressable>
            {extrasOpen ? (
              <View style={styles.extras}>
                {codexContextField}
                {engineField}
                {subagentField}
                {fastVisible && !retomavel ? (
                  <View style={styles.group}>
                    <SettingRow icon="Zap" label={m.native_ctl_speed()} disabled={!fastAvailable} value={speedLabel(speed)}
                      menuTitle={m.native_ctl_speed()}
                      actions={SPEED_TIERS.map((tier) => ({ id: tier, title: speedLabel(tier), state: on(speed === tier),
                        subtitle: tier === 'ultrafast' && !ultrafastAvailable ? m.native_ctl_speed_ultrafast_unavailable() : speedHint(tier),
                        attributes: { disabled: tier === 'ultrafast' && !ultrafastAvailable } }))}
                      onAction={(id) => void chooseSpeed(id as Tier)} />
                  </View>
                ) : null}
                {resumeField}
              </View>
            ) : null}
          </ScrollView>
        )}
        {folderPanel}
        {branchPanel}
        {accountPanel}
      </View>
    );
  }

  return (
    <>
    <NewConversation
      home={home}
      server={active}
      destination={destination}
      destinationPending={!picked}
      providerLabel={providerName(provider)}
      folderPanel={folderMenu}
      topPills={(openFolder) => {
        // A pasta mora no título, no meio da tela: "O que vamos fazer em [pasta]?", e a máquina logo abaixo.
        return noProject ? (
          <>
            <Text style={styles.heroText} accessibilityRole="header">{m.native_new_chat_hero()}</Text>
            {hasSameFolder ? <Text style={styles.heroNote}>{m.criar_ja_existe()}</Text> : null}
            <View style={styles.heroMachine}>{machinePill}</View>
            <View style={[styles.headingLine, styles.heroLinkRow]}>
              <Text style={styles.heroHint}>{`${m.native_new_chat_no_project_line()} · `}</Text>
              <Pressable ref={setFolderRef} onLayout={folderTour.onLayout} onPress={() => openFolder(folderRef.current)} hitSlop={LINK_SLOP} accessibilityRole="button"
                accessibilityLabel={`${m.native_new_chat_folder()}: ${folderLabel}`}>
                <Text style={[styles.headingLink, styles.heroLink]}>{m.native_new_chat_choose_folder()}</Text>
              </Pressable>
            </View>
            {recentLine}
          </>
        ) : (
          <>
            <Text style={styles.heroText} accessibilityRole="header">{m.native_new_chat_hero_in()}</Text>
            <View style={styles.headingLine}>
              <Pressable ref={setFolderRef} onLayout={folderTour.onLayout} onPress={() => openFolder(folderRef.current)} hitSlop={12} accessibilityRole="button"
                accessibilityLabel={`${m.native_new_chat_folder()}: ${folderLabel}`} style={styles.headingFolder}>
                <Icon name="Folder" size={24} color={theme.tokens.accent.base} />
                <Text style={[styles.heroText, styles.headingFolderText]} numberOfLines={1}>{folderLabel}</Text>
                <Icon name="ChevronDown" size={20} color={theme.tokens.text.muted} />
              </Pressable>
              <Text style={styles.heroText}> ?</Text>
            </View>
            {/* O aviso é sobre a pasta, então mora colado nela, discreto. */}
            {hasSameFolder ? <Text style={styles.heroNote}>{m.criar_ja_existe()}</Text> : null}
            <View style={styles.heroMachine}>{machinePill}</View>
            {ruleLine ? <View style={styles.heroRule}>{ruleLine}</View> : null}
            {!active.invite ? (
              <Pressable onPress={() => { void pickByHand(NO_PROJECT_CWD); }} hitSlop={LINK_SLOP} accessibilityRole="button"
                accessibilityHint={m.native_new_chat_no_project_hint()} style={styles.heroLinkRow}>
                <Text style={[styles.headingLink, styles.heroLink]}>{m.native_new_chat_start_without_project()}</Text>
              </Pressable>
            ) : null}
            {recentLine}
          </>
        );
      }}
      optionPills={(
        <>
          {/* Onde o agente trabalha (com projeto), a conta e o terminal, este só com o ícone. */}
          {branchPicker ? <QuietPill ref={branchRef} icon="GitBranch" aria={m.native_create_checkout_branch()} label={placeLabel} onPress={openBranch} /> : null}
          {accountPill}
          {/* Sem o texto, a cor diz o modo: realçado quando a sessão nasce no terminal. */}
          <QuietPill {...terminalChoice} iconOnly tone={sessionHeadless ? undefined : 'accent'} />
        </>
      )}
      providerChip={providerChip}
      resume={provider === 'codex' && retomaveis.length ? {
        entries: retomaveis.map((entry) => ({ id: entry.session_id, label: contextRefsPlainText(entry.ultima || entry.preview || '') || entry.session_id })),
        busy: retomando,
        onPick: (id) => { void handleResume(id); },
      } : null}
      notices={notices}
      optionNotice={accountNotice}
      body={body}
      takePrewarm={takePrewarm}
      resumePrewarm={resumePrewarm}
      blocked={blocked || branchBlocked}
      forward={elsewhere ? { at: elsewhere.at, machine: elsewhere.server } : null}
      commandSource={provider === 'claude' ? {
        // A mesma conta que vai no corpo da criação; sem pasta, a lista traz o que é da conta.
        cwd: picked,
        configDir: accountChosen || accountSuggested || !!switchedFrom ? selectedConfig : null,
        headless: canHeadless && headless,
      } : null}
      keyboardOffset={keyboardOffset}
    />
    {branchPanel}
    {accountPanel}
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  form: { flex: 1 },
  pair: { gap: theme.base.space[2] },
  pairFolder: {
    minHeight: 44, flexDirection: 'row', alignItems: 'center', borderWidth: 1, borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.md, backgroundColor: superficie(theme), paddingRight: theme.base.space[1],
  },
  pairFolderMain: { flex: 1, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3] },
  pairFolderText: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  pairFolderIcon: { minWidth: 36, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  pairPills: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[1] },
  ruleLine: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', columnGap: theme.base.space[2], rowGap: theme.base.space[1], paddingHorizontal: theme.base.space[2] },
  ruleText: { flexShrink: 1, fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  navbar: { minHeight: 48, flexDirection: 'row', alignItems: 'center', paddingHorizontal: theme.base.space[3] },
  navSide: { minWidth: 72, minHeight: 44, justifyContent: 'center' },
  navRight: { alignItems: 'flex-end' },
  navTitle: { flex: 1, textAlign: 'center', fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  navAction: { fontSize: theme.base.text.base, color: theme.tokens.accent.base },
  navStrong: { fontWeight: theme.base.weight.semibold },
  subscreen: { flex: 1, paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[3] },
  formScroll: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[8] },
  group: { backgroundColor: superficie(theme), borderRadius: theme.base.radius.lg, overflow: 'hidden' },
  prompt: { padding: theme.base.space[3], gap: theme.base.space[1.5] },
  promptText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  pillAnchor: { flexShrink: 1, minWidth: 0 },
  pickerWrap: { minHeight: 380, flex: 1 },
  more: { minHeight: 36, paddingHorizontal: theme.base.space[2], justifyContent: 'center' },
  extras: { gap: theme.base.space[3], padding: theme.base.space[2] },
  input: {
    flex: 1,
    height: 44,
    backgroundColor: superficie(theme),
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.md,
    color: theme.tokens.text.primary,
    fontSize: theme.base.text.sm,
    paddingHorizontal: theme.base.space[3],
  },
  pickedPath: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  rowCenter: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  hint: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  hintAlerta: { color: theme.tokens.status.warning },
  accountNote: {
    marginHorizontal: theme.base.space[3], marginBottom: theme.base.space[1.5], padding: theme.base.space[2], gap: theme.base.space[1],
    borderRadius: theme.base.radius.md, borderWidth: 1, borderColor: theme.tokens.status.warning, backgroundColor: superficie(theme),
  },
  accountNoteText: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  accountNoteAction: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
  headingLine: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'center' },
  heroText: { fontSize: theme.base.text.xxl, lineHeight: 38, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary, textAlign: 'center' },
  heroHint: { fontSize: theme.base.text.base, color: theme.tokens.text.secondary },
  heroLink: { fontSize: theme.base.text.base },
  // Título, máquina e "sem projeto" em três partes, com o mesmo respiro entre elas.
  heroMachine: { marginTop: theme.base.space[3] },
  heroRule: { marginTop: theme.base.space[2], alignItems: 'center' },
  heroLinkRow: { marginTop: theme.base.space[2] },
  heroNote: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted, textAlign: 'center', marginTop: theme.base.space[1], paddingHorizontal: theme.base.space[4] },
  // Pastas recentes sob o título: atalhos em grade, ícone e nome, um toque troca a pasta.
  recents: { width: '100%', maxWidth: 420, alignSelf: 'center', gap: theme.base.space[3], marginTop: theme.base.space[6], paddingHorizontal: theme.base.space[4] },
  recentsLabel: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted, textAlign: 'center' },
  recentGrid: { flexDirection: 'row', gap: theme.base.space[3] },
  recentItem: {
    flex: 1, minHeight: 72, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.md, borderWidth: 1, borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme),
  },
  recentsPair: { marginTop: 0, paddingHorizontal: 0, maxWidth: undefined },
  recentName: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary, textAlign: 'center' },
  // A pasta do título: sublinhada, para se ler como o que dá para trocar.
  headingFolder: {
    flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], maxWidth: '100%',
    borderBottomWidth: 1, borderBottomColor: theme.tokens.accent.dim,
  },
  headingFolderText: { flexShrink: 1, color: theme.tokens.accent.base },
  headingLink: { fontSize: theme.base.text.sm, color: theme.tokens.accent.base },
  hintSm: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted, marginTop: theme.base.space[1] },
  field: { gap: theme.base.space[2] },
  label: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, fontWeight: theme.base.weight.medium },
  selectBtn: {
    height: 44,
    backgroundColor: superficie(theme),
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.md,
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    paddingHorizontal: theme.base.space[3],
  },
  selectTxt: { color: theme.tokens.text.primary, fontSize: theme.base.text.sm, flex: 1 },
  selectChevron: { marginLeft: theme.base.space[2] },
  error: { color: theme.tokens.status.error, fontSize: theme.base.text.sm },
  primaryDis: { opacity: 0.5 },
  ghostButton: { height: 44, borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.md, justifyContent: 'center', alignItems: 'center' },
  ghostTxt: { color: theme.tokens.text.secondary, fontSize: theme.base.text.sm },
}));

