import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View, useWindowDimensions, type NativeScrollEvent, type NativeSyntheticEvent } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { LegendList, type LegendListRef } from '@legendapp/list/react-native';
import { KeyboardController } from 'react-native-keyboard-controller';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { arrivedCount } from './arrivals';
import { Icon } from '../ui/Icon';
import { superficie } from '../theme/superficie';
import { UserBubble } from './UserBubble';
import { QueuedBubble } from './QueuedBubble';
import { AssistantBubble } from './AssistantBubble';
import { OrqTimelineEntry } from './OrqTimelineEntry';
import { ClaudeNotice } from './ClaudeNotice';
import { CompactedLine } from './CompactedLine';
import { fixTracker, isFixRunningNote, isNoticeLine, noticePhrase, type FixState } from '../features/notices/notices';
import { PreviewBubble } from './PreviewBubble';
import { ToolGroup } from './tools/ToolGroup';
import { ToolCard } from './tools/ToolCard';
import { WorkingLine, type Work } from './LiveWork';
import { AgentGroup, AgentRunsContext, RunningAgents, type AgentRuns } from './AgentGroup';
import { SubagentCard } from './SubagentCard';
import { workActivity } from './liveWork';
import { PauseOffScreen, ScrollWatch, useScrollWatch } from '../ui/onScreen';
import { noteScroll } from '../ui/scrollActivity';
import { internalReplyFilter, placeVisualRows, projectConversation, toolFilter, turnStart, type ConversationProjection, type ListRow } from './conversationProjection';
import { conversationInset } from './conversationColumn';
import { ToolDetailSheet, type ToolDetailHandle } from './tools/ToolDetailSheet';
import { detailResult, WorkDetailContext } from './tools/workDetail';
import { MessageRail, type MessageRailHandle, type OwnMessage } from './MessageRail';
import { HtmlPageCard } from './tools/HtmlPageCard';
import { ComputerRun, openComputerRuns } from './tools/ComputerRun';
import { SentFiles } from './CitedFiles';
import { isAgentSpeech, isOwnMessage, isSendUserFile, isSubagent, locateInMarkdown, modelDisplay, reachedAgent, type QuoteRef } from '@hangar/core';
import { ProviderGlyph } from '../ui/ProviderGlyph';
import { useCiteDialog } from '../stores/citeDialog';
import { contextRefsKey } from '../stores/contextRefs';
import { flashQuoteSource } from '../stores/quoteFlash';
import { chatJumpRoute, consumeChatJump, JUMP_TTL_MS, useChatJump } from '../stores/chatJump';
import { ConversationGallery, type ConversationGalleryHandle } from './ConversationGallery';
import { GalleryContext } from './galleryContext';
import { collectKnownCoordinationChildren, currentTool, currentToolLabel, directChat, echoInQueuePanel, hexParaRgb, isCoordOnlyReply, isHiddenCoordinationEvent, isInternalCoordReply, midTurn, linkedChildrenForParent, needsCoordPrefixBuffer, pendingTool, planDisplayText, taskColumns, unseenLivePages, type LivePage, type AgentRun, type ChatEvent, type QueuePanel, type SessionInfo, type StateEvent, type SubagentsRunning, type VisualPair } from '@hangar/core';
import { useShallow } from 'zustand/shallow';
import { useServers } from '../stores/servers';
import { backGestureListDragged, backGestureListGliding, backGestureTouch } from '../net/backGestureProbe';
import { useSessions } from '../stores/sessions';
import { useCoordinationBeta } from '../stores/coordinationBeta';
import { CoordinationFloat } from './CoordinationFloat';
import { VisualTurnCard } from '../features/visual/VisualCard';
import { dismissVisualPairs } from '../features/visual/store';
import { LazyVisualCompareSheet } from '../features/visual/LazyCompareSheet';
import { useAparencia } from '../stores/aparencia';
import { TaskList } from './TaskList';
import { sameMessage, type PendingMsg } from './pending';
import { FlightDestination, flightRoute } from './SendFlight';
import * as m from '@hangar/core/src/paraglide/messages';

// Lista de bolhas do chat. A janela de render da PWA (WINDOW=120 eventos montados) aqui é
// a virtualização nativa do LegendList: ele só monta o visível + buffer, então o store
// pode manter os events completos e a lista continua barata — mesmo objetivo, menos código.
//
// onStartReached dispara loadOlder (busca o histórico anterior sob demanda); os avisos
// olderFailed ficam no rodapé da lista (réguas: falha não some calada).

// O LegendList só redesenha a linha quando o item muda: o estado da conversa que muda sem mudar a linha
// (fim do turno, campo de mensagem, aviso, conserto) chega às bolhas por aqui.
interface RowLive {
  letteredId: string | null;
  working: boolean;
  canQuote: boolean;
  problem: StateEvent['problema'];
  headless: boolean | undefined;
  fixes: ReadonlyMap<string, FixState>;
  /** Chamadas do Computer Use que ainda rodam. */
  computerRuns: ReadonlySet<string>;
}
const RowLiveContext = createContext<RowLive>({ letteredId: null, working: false, canQuote: false, problem: undefined, headless: undefined, fixes: new Map(), computerRuns: new Set() });

// A linha ao vivo e o trecho em que ela mora. Contexto próprio: a ação que troca redesenha só esse trecho.
const WorkContext = createContext<{ host: string; work: Work } | null>(null);

// Sem `anchor`, a lista presa ao fim segura a última linha à vista, e um grupo aberto no meio da leitura subia e saía do lugar.
const KEEP_FIRST_VISIBLE = { data: true, size: true, anchor: 'start' } as const;

function FoldGroup({ id, ...props }: Omit<ComponentProps<typeof ToolGroup>, 'work'> & { id: string }) {
  const live = useContext(WorkContext);
  return <ToolGroup {...props} work={live?.host === id ? live.work : undefined} />;
}

function LiveAssistant(props: Omit<ComponentProps<typeof AssistantBubble>, 'canQuote' | 'lettered'>) {
  const live = useContext(RowLiveContext);
  return <AssistantBubble {...props} canQuote={live.canQuote} lettered={props.eventId === live.letteredId} />;
}

function LiveQueued(props: Omit<ComponentProps<typeof QueuedBubble>, 'working' | 'problem' | 'headless'>) {
  const live = useContext(RowLiveContext);
  return <QueuedBubble {...props} working={live.working} problem={live.problem} headless={live.headless} />;
}

function LiveNotice(props: Omit<ComponentProps<typeof ClaudeNotice>, 'fix'>) {
  const { fixes } = useContext(RowLiveContext);
  return <ClaudeNotice {...props} fix={fixes.get(props.event.id)} />;
}

function LiveComputer(props: Omit<ComponentProps<typeof ComputerRun>, 'live'>) {
  const { computerRuns } = useContext(RowLiveContext);
  return <ComputerRun {...props} live={computerRuns.has(props.use.tool_use_id ?? '')} />;
}

interface Props {
  events: ChatEvent[];
  eventsRevision?: number;
  preview: string;
  previewMd?: boolean; // prévia do agente = markdown (default true = comportamento antigo)
  session?: Pick<SessionInfo, 'provider' | 'headless' | 'plugin_tool_servers' | 'cwd'> | null;
  olderFailed: '' | 'failed' | 'unjoinable';
  olderLoading?: boolean;
  onLoadOlder: () => void;
  // As marcas das mensagens da pessoa na margem; `hasOlder`: a conversa ainda tem parte antiga para carregar.
  messageRail?: boolean;
  hasOlder?: boolean;
  pending?: PendingMsg[];
  optionsSlot?: ReactNode;
  // Fica parado no canto de baixo, por cima da conversa, à esquerda do "ir pro fim" (a pílula da pergunta pendente).
  floating?: ReactNode;
  sessionName?: string;
  serverId?: string;
  // Altura da caixa que flutua por cima do fim da lista: o último item rola até ficar acima dela.
  bottomInset?: number;
  alignItemsAtEnd?: boolean;
  preserveToolGroupPosition?: boolean;
  maxReading?: number;
  // Bloco "trabalhando" do fim (ausente = lista só de leitura, como a do subagente).
  stateEvent?: StateEvent | null;
  turnSeen?: number | null;
  pensamento?: string;
  ferramenta?: { nome: string; input: Record<string, unknown> } | null;
  // Subagentes rodando de verdade, pelo fold de atividade: saem do meio da conversa e ficam grudados no fim até acabarem.
  agentesRodando?: AgentRun[];
  // Todos os da conversa, com o que a lista de subagentes diz de cada um.
  agentRuns?: AgentRun[];
  agentSubagents?: Pick<AgentRuns, 'subs' | 'error'> & { retry: () => void };
  onOpenAgent?: AgentRuns['onOpen'];
  // Subagentes rodando pela conversa e pela lista: a sessão parada ainda tem trabalho em segundo plano.
  subagents?: SubagentsRunning | null;
  // Mensagens que esperam a vez no painel "Na fila": a bolha delas sai da conversa até a entrega.
  queuePanel?: QueuePanel;
  // Páginas do SSE `page` ainda sem a chamada no transcript (script que não terminou): cartão no fim da conversa.
  livePages?: readonly LivePage[];
  // Prints de antes e depois da sessão (só do dono): um cartão no fim de cada turno que os tirou.
  visualPairs?: readonly VisualPair[];
  // A tela tem campo de mensagem: só então o menu da seleção oferece "Citar" (sem campo, a citação
  // iria para uma bandeja que ninguém envia).
  canQuote?: boolean;
  /** Ativa o filtro e a pílula flutuante da Nova coordenação (somente no chat principal, nunca em arquivo/subagente). */
  coordinationEnabled?: boolean;
}

const SEM_AGENTES: AgentRun[] = [];
const NO_SUBAGENTS: NonNullable<Props['agentSubagents']> = { subs: [], error: '', retry: () => {} };
const SEM_PAGINAS: readonly LivePage[] = [];
const SEM_PARES: readonly VisualPair[] = [];
const NO_OWN: readonly OwnMessage[] = [];

const keyOf = (row: ListRow) => row.id;

/** A mensagem no alto da tela, ou a última acima dela, com a distância até o alto. */
function topMessage(list: LegendListRef | null, rows: readonly ListRow[], padding: number, header: number): { id: string; offset: number } | null {
  const state = list?.getState?.();
  if (!state) return null;
  let above: string | null = null;
  for (let i = 0; i < rows.length; i++) {
    if (rows[i].type !== 'event') continue;
    const top = state.positionAtIndex(i) + padding + header - state.scroll;
    if (!Number.isFinite(top) || top >= state.scrollLength) break;
    if (top + (state.sizeAtIndex(i) ?? 0) > 0) return { id: rows[i].id, offset: top };
    above = rows[i].id;
  }
  return above === null ? null : { id: above, offset: padding };
}

export function MessageList({
  events,
  eventsRevision,
  preview,
  previewMd = true,
  session,
  olderFailed,
  olderLoading,
  onLoadOlder,
  messageRail = false,
  hasOlder = false,
  pending = [],
  optionsSlot,
  floating,
  sessionName,
  serverId,
  bottomInset = 0,
  alignItemsAtEnd = true,
  preserveToolGroupPosition = false,
  maxReading,
  stateEvent = null,
  turnSeen = null,
  pensamento = '',
  ferramenta = null,
  agentesRodando = SEM_AGENTES,
  agentRuns = agentesRodando,
  agentSubagents = NO_SUBAGENTS,
  onOpenAgent,
  subagents = null,
  queuePanel,
  livePages = SEM_PAGINAS,
  visualPairs = SEM_PARES,
  canQuote = false,
  coordinationEnabled = false,
}: Props) {
  const codex = session?.provider === 'codex';
  const rawPreview = codex ? planDisplayText(preview) : preview;
  const ensureCoordBeta = useCoordinationBeta((s) => s.ensureLoaded);
  useEffect(() => {
    if (!coordinationEnabled || !serverId) return;
    const srv = useServers.getState().servers.find((x) => x.id === serverId);
    ensureCoordBeta(srv);
  }, [coordinationEnabled, serverId, ensureCoordBeta]);
  const coordBeta = useCoordinationBeta((s) => (coordinationEnabled && serverId ? Boolean(s.enabledByServer[serverId]) : false));
  const coordShowAll = useCoordinationBeta((s) => (coordinationEnabled && serverId && sessionName ? Boolean(s.showAllBySession[`${serverId}::${sessionName}`]) : false));
  const filterChildChatter = coordinationEnabled && coordBeta && !coordShowAll;
  const showInternal = coordBeta && coordShowAll;
  const serverIdentEntries = useServers(
    useShallow((s) =>
      filterChildChatter
        ? s.servers.map(
            (srv) => `${srv.id}\0${srv.lan?.id || srv.remote?.id || srv.connect?.id || srv.label || srv.id}`,
          )
        : [],
    ),
  );
  const identByServer = useMemo(() => {
    const map = new Map<string, string>();
    for (const entry of serverIdentEntries) {
      const [id, ident] = entry.split('\0');
      if (id) map.set(id, ident || id);
    }
    return map;
  }, [serverIdentEntries]);
  const liveChildNames = useSessions(
    useShallow((s) => {
      if (!filterChildChatter || !serverId || !sessionName) return [];
      return linkedChildrenForParent(
        s.rows,
        { serverId, serverIdent: identByServer.get(serverId) ?? null, name: sessionName },
        identByServer,
      ).map((c) => c.displayName);
    }),
  );
  const liveChildKey = liveChildNames.join('\0');
  const knownChildren = useMemo(
    () => (filterChildChatter ? collectKnownCoordinationChildren(events, new Set(liveChildNames)) : new Set<string>()),
    [filterChildChatter, events, eventsRevision, liveChildKey],
  );
  const knownChildrenKey = useMemo(
    () => (filterChildChatter ? [...knownChildren].sort().join('\0') : ''),
    [filterChildChatter, knownChildren],
  );
  const turnRunning = stateEvent?.state === 'working';
  const turn = useMemo(
    () => (filterChildChatter ? midTurn(events, knownChildren, turnRunning) : null),
    [events, eventsRevision, filterChildChatter, knownChildrenKey, turnRunning],
  );
  const automaticTurn = turnRunning && !!turn?.automatic;
  const visiblePreview = !showInternal && rawPreview
    && ((filterChildChatter ? isCoordOnlyReply : isInternalCoordReply)(rawPreview) || needsCoordPrefixBuffer(rawPreview) || automaticTurn)
    ? ''
    : rawPreview;
  const dropInternal = useRef(internalReplyFilter());
  const filteredEvents = useMemo(
    () => {
      if (filterChildChatter) return events.filter((ev) => !isHiddenCoordinationEvent(ev, knownChildren) && !turn?.texts.has(ev));
      return showInternal ? events : dropInternal.current(events, eventsRevision);
    },
    [events, eventsRevision, filterChildChatter, showInternal, knownChildrenKey, turn],
  );
  const coordProjectionRef = useRef<{ filter: boolean; internal: boolean; childrenKey: string; shown: readonly ChatEvent[]; baseRev: number | undefined; rev: number }>({
    filter: filterChildChatter,
    internal: showInternal,
    childrenKey: knownChildrenKey,
    shown: filteredEvents,
    baseRev: eventsRevision,
    rev: 1,
  });
  let projectionRevision: number | undefined;
  if (eventsRevision !== undefined) {
    const cur = coordProjectionRef.current;
    // O texto que se revelou do meio do turno, ou a resposta final que voltou, muda a lista antes do fim dela.
    const kept = !filterChildChatter || cur.shown === filteredEvents
      || (cur.shown.length <= filteredEvents.length && cur.shown.every((ev, i) => ev === filteredEvents[i]));
    cur.shown = filteredEvents;
    if (cur.filter !== filterChildChatter || cur.internal !== showInternal || cur.childrenKey !== knownChildrenKey || cur.baseRev !== eventsRevision || !kept) {
      cur.filter = filterChildChatter;
      cur.internal = showInternal;
      cur.childrenKey = knownChildrenKey;
      cur.baseRev = eventsRevision;
      cur.rev += 1;
    }
    projectionRevision = cur.rev;
  }
  const detail = useRef<ToolDetailHandle>(null);
  const pref = useAparencia((s) => s.pensamentoTools);
  const look = useAparencia((s) => s.ferramentas);
  // Terminal e Claude Desktop agrupam toda sequência de chamadas e guardam o grupo aberto.
  const everyRun = look === 'terminal' || look === 'claudeDesktop';
  const preserveExpansion = preserveToolGroupPosition || everyRun;
  const tarefasLigadas = useAparencia((s) => s.tarefas);
  const hideTools = useAparencia((s) => !!s.hideTools);
  const dropTools = useMemo(() => toolFilter(tarefasLigadas), [tarefasLigadas]);
  const shownEvents = hideTools ? dropTools(filteredEvents, projectionRevision) : filteredEvents;
  const folha = useAparencia((s) => (s.leitura === 'sheet' ? s.solidezFolha : null));
  const { theme } = useUnistyles();
  const { width } = useWindowDimensions();
  const [boxWidth, setBoxWidth] = useState<number | null>(null);
  // Largura da coluna (Aparência › Texto da conversa): abaixo de 100% a conversa estreita no meio.
  const recuo = conversationInset(boxWidth ?? width, theme.conversa.coluna, theme.base.space[4], maxReading);
  const taskColsCap = taskColumns(
    Math.max(0, (boxWidth ?? width) - 2 * (theme.base.space[4] + Math.max(0, recuo)) - 2 * theme.base.space[3] - 2),
    3,
  );
  const previous = useRef<ConversationProjection | null>(null);
  // O eco preso a uma entrada da fila é a mensagem na tela: a bolha `queued-` dela fica fora, como a do painel.
  const hiddenQueue = useMemo(() => {
    const held = pending.flatMap((p) => (p.entry ? [{ id: p.entry.slice('queued-'.length), text: p.text, ts: null }] : []));
    return held.length ? { entries: [...(queuePanel?.entries ?? []), ...held], actions: queuePanel?.actions ?? false } : queuePanel;
  }, [pending, queuePanel]);
  // O mapa só troca quando um conserto muda: evento comum não redesenha as outras linhas.
  const fixTrack = useRef(fixTracker());
  const fixes = useMemo(() => fixTrack.current(events, eventsRevision), [events, eventsRevision]);
  const projection = projectConversation(previous.current, {
    events: shownEvents,
    eventsRevision: projectionRevision,
    hideTools,
    pref, merge: look === 'tree', everyRun, tasksEnabled: tarefasLigadas,
    pagesEnabled: !!sessionName, running: new Set(agentesRodando.map((a) => a.id)), queuePanel: hiddenQueue,
  });
  // Quando o tool_result da página entra no transcript, o cartão real toma o lugar do que esperava aqui.
  // Só num turno: sem estado lido ainda, ou com a sessão parada, o transcript manda.
  const turnState = stateEvent?.state || null;
  const waitingPages = useMemo(() => (sessionName && turnState ? unseenLivePages(livePages, events, turnState) : SEM_PAGINAS), [sessionName, livePages, events, turnState]);
  // Render descartado ou repetido não publica o seu cache nem modifica o snapshot anterior.
  useLayoutEffect(() => { previous.current = projection; }, [projection]);
  // O cartão de antes e depois entra depois da projeção: os pares mudam sem a conversa mudar.
  const previousList = useRef<ListRow[] | undefined>(undefined);
  const data = useMemo<ListRow[]>(() => (sessionName && serverId ? placeVisualRows(projection.data, visualPairs, previousList.current) : projection.data),
    [projection.data, visualPairs, sessionName, serverId]);
  useLayoutEffect(() => { previousList.current = data; }, [data]);
  // Só o cartão mais novo leva a dica do tour.
  const lastVisualId = useMemo(() => data.findLast((row) => row.type === 'visual')?.id ?? null, [data]);
  const lastCompactedId = useMemo(() => data.findLast((row) => row.type === 'event' && row.ev.compacted_tokens != null)?.id ?? null, [data]);
  const lastSubagentsId = useMemo(() => data.findLast((row) => row.type === 'agents' && row.calls)?.id ?? null, [data]);
  const [visualOpen, setVisualOpen] = useState<{ ids: string[]; index: number } | null>(null);
  const openVisual = useCallback((ids: string[], index: number) => setVisualOpen({ ids, index }), []);
  const dismissVisual = useCallback((ids: string[]) => {
    if (serverId && sessionName) dismissVisualPairs(serverId, sessionName, ids);
  }, [serverId, sessionName]);
  const closeVisual = useCallback(() => setVisualOpen(null), []);
  const stepVisual = useCallback((index: number) => setVisualOpen((open) => (open ? { ...open, index } : open)), []);
  // Linha que chega com a conversa aberta entra esmaecendo, uma vez; a resposta que toma o lugar da
  // prévia continua o mesmo texto e aparece direto. Quem entrou fica com o invólucro: tirá-lo
  // remontaria a bolha.
  const reducedMotion = useReducedMotion();
  const arrivals = useRef<{ keys: string[] | null; at: Map<string, number>; preview: number; sent: string[] }>({ keys: null, at: new Map(), preview: 0, sent: [] });
  const keys = useMemo(() => data.map(keyOf), [data]);
  if (visiblePreview) arrivals.current.preview = Date.now();
  if (arrivals.current.keys !== keys) {
    const now = Date.now();
    for (const row of data.slice(data.length - arrivedCount(arrivals.current.keys, keys))) {
      // A mensagem que toma o lugar do eco dela já estava na tela, como a resposta que toma o lugar da prévia.
      const heir = row.type === 'event' && (row.ev.kind === 'assistant_msg' ? now - arrivals.current.preview < 500
        : row.ev.kind === 'user_msg' && arrivals.current.sent.some((text) => sameMessage(text, row.ev.text ?? '')));
      if (!heir) arrivals.current.at.set(row.id, now);
    }
    arrivals.current.keys = keys;
  }
  arrivals.current.sent = pending.flatMap((p) => (p.queue ? [] : [p.text]));
  const route = sessionName && serverId ? flightRoute(serverId, sessionName) : null;
  const results = projection.results;
  const { details } = useContext(WorkDetailContext);
  const resultDe = useCallback((t: ChatEvent) => results.get(t.tool_use_id ?? '') ?? detailResult(details, t.tool_use_id), [results, details]);
  const { tools } = projection;
  const callDe = useCallback((t: ChatEvent) => tools.get(t.tool_use_id ?? '')?.find((ev) => ev.id === t.id) ?? t, [tools]);
  // Lidos na hora por referência: só o resultado de um subagente redesenha os grupos deles, não o de outra chamada.
  const latestResults = useRef(results);
  latestResults.current = results;
  const agentResults = useMemo(() => [...agentRuns.map((run) => run.id), ...[...agentRuns, ...agentSubagents.subs].map((item) => `task:${item.agentId}`)]
    .map((id) => results.get(id)), [agentRuns, agentSubagents, results]);
  const shownResults = useRef(agentResults);
  if (agentResults.length !== shownResults.current.length || agentResults.some((result, i) => result !== shownResults.current[i])) shownResults.current = agentResults;
  const ownResults = shownResults.current;
  const agentData = useMemo<AgentRuns>(() => ({
    runs: agentRuns, subs: agentSubagents.subs, error: agentSubagents.error, retry: agentSubagents.retry,
    resultOf: (id) => latestResults.current.get(id), onOpen: onOpenAgent,
  }), [agentRuns, agentSubagents, onOpenAgent, ownResults]);
  const abrirDetalhe = useCallback((ev: ChatEvent) => detail.current?.abrir(ev), []);
  // Toque numa citação: rola até a resposta de origem pelo índice da linha (a lista é virtualizada,
  // então não há nó para procurar). Origem fora do histórico carregado: nada acontece.
  const lista = useRef<LegendListRef>(null);
  const reading = useRef({ y: 0, atEnd: true });
  const [toolGroupPaused, setToolGroupPaused] = useState(false);
  const toolGroupPausedRef = useRef(false);
  const toolGroupMeasurement = useRef<{ before?: number; height?: number }>({});
  const pauseForToolGroup = useCallback(() => {
    reading.current.atEnd = false;
    toolGroupPausedRef.current = true;
    toolGroupMeasurement.current = { before: lista.current?.getState().contentLength };
    setToolGroupPaused(true);
  }, []);
  const resumeFollowing = useCallback(() => {
    reading.current.atEnd = true;
    toolGroupPausedRef.current = false;
    setToolGroupPaused(false);
  }, []);
  // Com o dedo na lista ou o impulso andando, nada a leva ao fim: a posição lida chega com atraso
  // e, logo depois de abrir a conversa, ainda diz "no fim".
  const dragging = useRef(false);
  const rail = useRef<MessageRailHandle>(null);
  const skippedWhileDragging = useRef(false);
  const coasting = useRef(false);
  const releaseTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(releaseTimer.current), []);
  // Rolagem do próprio app interrompe o impulso sem aviso de fim: o gesto acaba ali.
  const stopGesture = useCallback(() => {
    rail.current?.stopWaiting();
    clearTimeout(releaseTimer.current);
    dragging.current = false;
    coasting.current = false;
    skippedWhileDragging.current = false;
  }, []);
  const dataRef = useRef(data);
  const topPadding = theme.base.space[3];
  // O aviso do topo fica acima das linhas, e a posição delas na lista não o conta.
  const headerHeight = useRef(0);
  const onMetricsChange = useCallback(({ headerSize }: { headerSize: number }) => { headerHeight.current = headerSize; }, []);
  // Esconder ou mostrar as ferramentas tira e põe linhas: a mensagem que estava sendo lida fica onde estava.
  const toolsHidden = useRef(hideTools);
  const heldMessage = useRef<{ message: ReturnType<typeof topMessage> } | null>(null);
  if (toolsHidden.current !== hideTools) {
    toolsHidden.current = hideTools;
    heldMessage.current = { message: topMessage(lista.current, dataRef.current, topPadding, headerHeight.current) };
  }
  useEffect(() => { dataRef.current = data; }, [data]);
  useEffect(() => {
    if (!heldMessage.current) return;
    const { message } = heldMessage.current;
    heldMessage.current = null;
    const frame = requestAnimationFrame(() => {
      if (reading.current.atEnd) { void lista.current?.scrollToEnd({ animated: false }); return; }
      const index = message ? data.findIndex((row) => row.id === message.id) : -1;
      if (index >= 0) void lista.current?.scrollToIndex({ index, animated: false, viewPosition: 0, viewOffset: message!.offset });
    });
    return () => cancelAnimationFrame(frame);
    // Só a troca da opção reposiciona; a lista do mesmo desenho é a que acabou de mudar com ela.
  }, [hideTools]);
  // Medidas lidas na hora do toque, por referência: como dependência, cada mudança de altura do
  // campo de mensagem recriava o `goToQuote` e, com ele, o `renderItem` de todas as linhas.
  // A pílula da coordenação flutua sobre o fim da lista: a altura dela entra no espaço reservado embaixo.
  const [coordPillH, setCoordPillH] = useState(0);
  const endInset = bottomInset + (coordPillH > 0 ? coordPillH + theme.base.space[3] * 2 : 0);
  const layoutRef = useRef({ quoteGap: theme.base.space[3], bottomInset, animated: look !== 'terminal' });
  useEffect(() => { layoutRef.current = { quoteGap: theme.base.space[3], bottomInset, animated: look !== 'terminal' }; }, [theme.base.space, bottomInset, look]);
  const goToQuote = useCallback((ref: QuoteRef) => {
    const rows = dataRef.current;
    const { quoteGap } = layoutRef.current;
    const i = ref.source ? rows.findIndex((r) => r.type === 'event' && r.ev.id === ref.source) : -1;
    const row = rows[i];
    if (i < 0 || row?.type !== 'event' || !lista.current) return;
    const source = row.ev.text ?? '';
    flashQuoteSource(ref.source);
    stopGesture();
    // Começo da resposta no topo (viewPosition 0): com 0.3, resposta mais alta que a tela ficava
    // com o começo, e o trecho, acima da vista.
    void lista.current.scrollToIndex({ index: i, animated: false, viewPosition: 0, viewOffset: quoteGap }).then(() => {
      // Resposta mais alta que a tela: desce até onde o trecho está. Sem o layout do texto, a
      // posição sai da proporção do trecho na fonte, o que basta para deixá-lo à vista.
      setTimeout(() => {
        const list = lista.current;
        if (!list) return;
        const st = list.getState();
        const size = st.sizeAtIndex(i);
        // A lista passa por baixo do campo de mensagem: o que se vê é a altura menos essa faixa.
        // Com a altura inteira, o trecho no fim de uma resposta alta parava atrás do campo.
        const visible = st.scrollLength - layoutRef.current.bottomInset;
        if (!(size > visible * 0.6)) return;
        const at = locateInMarkdown(source, ref.text, ref.before, ref.after);
        if (!at || !source.length) return;
        const top = st.scroll + quoteGap;
        const target = top + size * (at.start / source.length) - visible * 0.25;
        const offset = Math.min(Math.max(target, st.scroll), top + size - visible);
        if (offset > st.scroll + 1) void list.scrollToOffset({ offset, animated: layoutRef.current.animated });
      }, 80);
    });
  }, [stopGesture]);
  // "Na conversa" da galeria: o começo da mensagem no topo, acesa como a origem de uma citação.
  const goToEvent = useCallback((eventId: string, animated = layoutRef.current.animated) => {
    const i = dataRef.current.findIndex((r) => r.type === 'event' && r.ev.id === eventId);
    if (i < 0 || !lista.current) return false;
    flashQuoteSource(eventId);
    stopGesture();
    void lista.current.scrollToIndex({ index: i, animated, viewPosition: 0, viewOffset: layoutRef.current.quoteGap });
    return true;
  }, [stopGesture]);
  const lastOwn = useRef(NO_OWN);
  const ownMessages = useMemo(() => {
    if (!messageRail) return NO_OWN;
    // A mensagem digitada no Claude vem sem hora: vale a da primeira fala do turno dela.
    const own = data.flatMap((row, index): OwnMessage[] => (row.type === 'event' && isOwnMessage(row.ev)
      ? [{ id: row.ev.id, index, at: turnStart(data, index), text: row.ev.task_card?.title ?? row.ev.text ?? '' }] : []));
    // A mesma lista enquanto só o agente trabalha: as marcas não são redesenhadas a cada chamada.
    const before = lastOwn.current;
    if (own.length !== before.length || own.some((item, i) => item.id !== before[i].id || item.index !== before[i].index
      || item.at !== before[i].at || item.text !== before[i].text)) lastOwn.current = own;
    return lastOwn.current;
  }, [messageRail, data]);
  const measureRows = useCallback(() => {
    const state = lista.current?.getState?.();
    return state ? (index: number) => state.positionAtIndex(index) + topPadding + headerHeight.current - state.scroll : null;
  }, [topPadding]);
  // Sem animação: de uma mensagem a outra pode haver centenas de linhas que a lista nunca mediu.
  const goToOwn = useCallback((id: string) => { reading.current.atEnd = false; goToEvent(id, false); }, [goToEvent]);
  const gallery = useRef<ConversationGalleryHandle>(null);
  const openGallery = useCallback((key: string) => gallery.current?.open(key) ?? false, []);
  const jumpRoute = sessionName && serverId ? chatJumpRoute(serverId, sessionName) : null;
  const jump = useChatJump((s) => (jumpRoute && s.request?.route === jumpRoute ? s.request : null));
  useEffect(() => {
    // Outra lista da mesma sessão (a de um subagente) não acha a mensagem e deixa o pedido para esta.
    if (jump && Date.now() - jump.at < JUMP_TTL_MS && goToEvent(jump.eventId)) {
      reading.current.atEnd = false;
      consumeChatJump(jump.n);
    }
    // `data`: a lista pode ter montado só com o fim da conversa, e a mensagem chega com o resto.
  }, [jump, goToEvent, data]);
  const working = stateEvent?.state === 'working';
  const desde = !working ? null : projection.lastSent === null ? turnSeen
    : turnSeen === null ? projection.lastSent : Math.max(projection.lastSent, turnSeen);
  // Letras clicáveis só na última resposta, com o turno encerrado e campo para receber a escolha: é ela que espera.
  const letteredId = useMemo(() => {
    if (!canQuote || working) return null;
    for (let i = filteredEvents.length - 1; i >= 0; i--) {
      const ev = filteredEvents[i];
      if (ev.kind === 'assistant_msg') return isNoticeLine(ev) ? null : ev.id;
      if (reachedAgent(ev)) return null;
    }
    return null;
    // `eventsRevision`: o store pode trocar o conteúdo sem trocar a lista.
  }, [filteredEvents, eventsRevision, canQuote, working]);
  const problem = stateEvent?.problema;
  const headless = stateEvent?.headless ?? directChat(session?.provider, session?.headless);
  // Sem estado lido ainda, a chamada sem resultado conta como rodando. O conjunto só troca quando uma delas começa ou acaba.
  const turnOpen = !stateEvent?.state || working || stateEvent.state === 'awaiting_input';
  const computerIds = useMemo(() => (turnOpen ? openComputerRuns(projection.rows, events).join('\0') : ''), [turnOpen, projection, events]);
  const computerRuns = useMemo(() => new Set(computerIds ? computerIds.split('\0') : []), [computerIds]);
  const rowLive = useMemo(() => ({ letteredId, working, canQuote, problem, headless, fixes, computerRuns }), [letteredId, working, canQuote, problem, headless, fixes, computerRuns]);
  const ferramentaEv = useMemo<ChatEvent | null>(
    () => (ferramenta ? { kind: 'tool_use', id: 'ferramenta-viva', tool_name: ferramenta.nome, tool_input: ferramenta.input } : null),
    [ferramenta],
  );
  // A chamada que a conversa ainda espera diz a ação na hora, também a rápida. O Antigravity só a mostra na faixa do
  // terminal, que chega pela lista de sessões.
  const listedTool = useSessions((s) => (session?.provider === 'antigravity'
    ? s.rows.find((r) => r.serverId === serverId && r.name === sessionName)?.current_tool ?? null : null));
  const tool = useMemo(() => (ferramenta ? currentTool(ferramenta.nome, ferramenta.input) : pendingTool(events)) ?? listedTool,
    [ferramenta, events, eventsRevision, listedTool]);
  const doing = tool && currentToolLabel(tool);
  const activity = workActivity(tool?.family, !!visiblePreview);
  const thinking = pensamento.trim() ? pensamento : '';
  const work = useMemo<Work>(() => ({ label: stateEvent?.label, doing, since: desde, activity, thinking, writing: ferramentaEv }),
    [stateEvent?.label, doing, desde, activity, thinking, ferramentaEv]);
  // Uma linha só diz o que acontece: na Árvore, ela mora no trecho de trabalho do fim da conversa, e a do rodapé entra
  // quando não há esse trecho ou as ferramentas estão escondidas. O que espera na fila e a lista de tarefas aberta ficam depois do trabalho e não o encerram.
  const liveLine = working || !!thinking || !!ferramentaEv;
  const tail = data.findLast((row) => row.type !== 'tasks' && !(row.type === 'event' && row.ev.id.startsWith('queued-')));
  const workHost = look === 'tree' && !hideTools && liveLine && tail?.type === 'fold' && !visiblePreview && !waitingPages.length
    && !pending.some((p) => p.solid && !p.queue) ? tail.id : null;
  // O cartão do Computer Use no fim já diz o que acontece agora.
  const [plainRuns, setPlainRuns] = useState<ReadonlySet<string>>(() => new Set());
  const onPlainRun = useCallback((id: string, plain: boolean) => setPlainRuns((now) => {
    if (now.has(id) === plain) return now;
    const next = new Set(now);
    if (plain) next.add(id); else next.delete(id);
    return next;
  }), []);
  const computerLive = tail?.type === 'computer' && !!sessionName && !!serverId && computerRuns.has(tail.ev.tool_use_id ?? '')
    && !plainRuns.has(tail.ev.tool_use_id ?? '') && !thinking && !ferramentaEv;
  const hosted = useMemo(() => (workHost ? { host: workHost, work } : null), [workHost, work]);

  // Na conversa do subagente, o primeiro pedido é de quem o abriu, não de quem lê.
  const requestFrom = useSessions((s) => {
    const row = s.rows.find((r) => r.serverId === serverId && r.name === sessionName);
    return row && isSubagent(row) ? row.linked_by ?? undefined : undefined;
  });
  const renderRow = useCallback((item: ListRow) => {
    switch (item.type) {
      case 'visual':
        return <VisualTurnCard pairs={item.pairs} serverId={serverId ?? ''} sessionName={sessionName ?? ''} onOpen={openVisual}
          onDismiss={dismissVisual} tour={item.id === lastVisualId} />;
      case 'fold':
        return (
          <>
            {hideTools && item.parts.every(isSendUserFile) ? null : <FoldGroup id={item.id} parts={item.parts} summary={item.summary} resultOf={item.resultOf!} onAbrir={abrirDetalhe} onExpand={preserveExpansion ? pauseForToolGroup : undefined} look={look} pluginServers={session?.plugin_tool_servers ?? undefined} />}
            {sessionName && item.parts.some(isSendUserFile) ? <SentFiles parts={item.parts} sessionName={sessionName} serverId={serverId} /> : null}
          </>
        );
      case 'agents':
        return item.calls && serverId && sessionName ? <SubagentCard serverId={serverId} parent={sessionName} calls={item.calls} tour={item.id === lastSubagentsId} />
          : <AgentGroup parts={item.parts} onExpand={preserveExpansion ? pauseForToolGroup : undefined} />;
      case 'tasks':
        return <TaskList tasks={item.tasks} columns={taskColsCap} />;
      case 'page':
        return <HtmlPageCard page={item.page} sessionName={sessionName ?? ''} serverId={serverId} />;
      case 'computer': {
        const onExpand = preserveExpansion ? pauseForToolGroup : undefined;
        const result = item.resultOf?.(item.ev) ?? null;
        const common = <FoldGroup id={item.id} parts={[item.ev]} resultOf={() => result} onAbrir={abrirDetalhe} onExpand={onExpand} look={look} pluginServers={session?.plugin_tool_servers ?? undefined} />;
        // Conversa arquivada não tem a sessão de onde ler as etapas.
        return sessionName && serverId
          ? <LiveComputer use={item.ev} result={result} sessionName={sessionName} serverId={serverId} onOpen={abrirDetalhe} onExpand={onExpand} onPlain={onPlainRun} fallback={common} />
          : common;
      }
      case 'event': {
        const ev = item.ev;
        if (ev.kind === 'user_msg') {
          if (ev.id.startsWith('queued-') || ev.id.startsWith('held:') || ev.desistiu || ev.hook_error != null) {
            return <LiveQueued event={ev}
              provider={session?.provider} sessionName={sessionName} serverId={serverId} onQuoteClick={goToQuote} />;
          }
          return <UserBubble text={ev.text ?? ''} sessionName={sessionName} serverId={serverId} ts={ev.ts} eventId={ev.id} imageCount={ev.image_count ?? 0} onQuoteClick={goToQuote} requestFrom={requestFrom} card={ev.task_card} />;
        }
        if (isNoticeLine(ev) && (ev.kind === 'assistant_msg' || ev.kind === 'notice')) {
          if (isFixRunningNote(ev)) return null;
          return <LiveNotice event={ev} serverId={serverId} sessionName={sessionName} />;
        }
        if (ev.kind === 'handoff') return <HandoffLine event={ev} />;
        if (isAgentSpeech(ev)) {
          return <LiveAssistant text={ev.text ?? ''} sessionName={sessionName} serverId={serverId} ts={ev.ts} eventId={ev.id} />;
        }
        if (ev.kind === 'notice') {
          if (ev.orq) return <OrqTimelineEntry event={ev} serverId={serverId} sessionName={sessionName} dayTs={item.dayTs} />;
          if (ev.compacted_tokens != null) {
            return <CompactedLine tokens={ev.compacted_tokens} serverId={serverId} sessionName={sessionName} tour={item.id === lastCompactedId} />;
          }
          return <NoticeLine text={noticePhrase(ev)} />;
        }
        return null;
      }
      default: {
        const nunca: never = item;
        return nunca;
      }
    }
  }, [abrirDetalhe, sessionName, serverId, look, hideTools, session?.provider, session?.plugin_tool_servers, goToQuote, preserveExpansion, pauseForToolGroup, taskColsCap, openVisual, dismissVisual, lastVisualId, lastSubagentsId, lastCompactedId, requestFrom]);
  const renderItem = useCallback(({ item }: { item: ListRow }) => {
    const row = renderRow(item);
    const arrived = arrivals.current.at.get(item.id);
    if (arrived === undefined || !row) return row;
    const fresh = !reducedMotion && look !== 'terminal' && Date.now() - arrived < 1000;
    return <Animated.View entering={fresh ? FadeIn.duration(220) : undefined}>{row}</Animated.View>;
  }, [renderRow, reducedMotion, look]);

  // "Ir pro fim" (como o web): aparece com mais de uma tela entre o que se vê e o fim. Mensagem que
  // chega nesse meio-tempo muda o botão pra aviso, senão a conversa anda sem a pessoa saber.
  const [longeDoFim, setLongeDoFim] = useState(false);
  const scrollWatch = useScrollWatch();
  // Com as ferramentas escondidas, só linha à vista é novidade.
  const contadas: readonly { id: string }[] = hideTools ? data : filteredEvents;
  const chegou = contadas.length;
  const topo = contadas[0]?.id;
  const filtro = `${hideTools} ${filterChildChatter} ${showInternal}`;
  const vistoAte = useRef({ filtro, n: chegou, topo });
  if (vistoAte.current.filtro !== filtro) vistoAte.current = { filtro, n: chegou, topo };
  else if (vistoAte.current.topo !== topo) {
    // O que entra em cima é passado, não novidade.
    const { n, topo: antes } = vistoAte.current;
    vistoAte.current = { filtro, n: n + Math.max(contadas.findIndex((x) => x.id === antes), 0), topo };
  }
  useEffect(() => {
    if (!longeDoFim) vistoAte.current.n = chegou;
  }, [longeDoFim, chegou]);
  const temNovas = longeDoFim && chegou > vistoAte.current.n;
  const onScroll = useCallback((e: NativeSyntheticEvent<NativeScrollEvent>) => {
    const { contentOffset, contentSize, layoutMeasurement } = e.nativeEvent;
    let y = contentOffset.y;
    let height = contentSize.height;
    let viewport = layoutMeasurement.height;
    if (toolGroupPausedRef.current) {
      const state = lista.current?.getState();
      if (!state || !Number.isFinite(state.contentLength) || !(state.contentLength > 0)
        || !Number.isFinite(state.scroll) || !Number.isFinite(state.scrollLength) || !(state.scrollLength > 0)) return;
      // O evento pode ter sido retido antes da expansão, até antes da nova medida.
      const measurement = toolGroupMeasurement.current;
      if (!(Number.isFinite(measurement.before) && state.contentLength !== measurement.before)
        && state.contentLength !== measurement.height) return;
      y = state.scroll;
      height = state.contentLength;
      viewport = state.scrollLength;
    }
    if (!Number.isFinite(y) || !Number.isFinite(height) || !(viewport > 0)) return;
    const falta = height - y - viewport;
    reading.current = { y, atEnd: falta < 64 };
    if (reading.current.atEnd && toolGroupPausedRef.current) resumeFollowing();
    setLongeDoFim(falta > viewport);
  }, [resumeFollowing]);
  const settle = useCallback(() => {
    clearTimeout(releaseTimer.current);
    dragging.current = false;
    coasting.current = false;
    backGestureListGliding(false);
    const skipped = skippedWhileDragging.current;
    skippedWhileDragging.current = false;
    // Parou no fim depois de chegar linha durante o gesto: faz a ida ao fim que ficou para trás.
    if (skipped && reading.current.atEnd && !toolGroupPausedRef.current) void lista.current?.scrollToEnd({ animated: false });
  }, []);
  // Impulso sem notícia por 500 ms acabou, mesmo que o aviso de fim não chegue.
  const armCoastingStall = useCallback(() => {
    clearTimeout(releaseTimer.current);
    releaseTimer.current = setTimeout(settle, 500);
  }, [settle]);
  const onListScroll = useCallback((e: NativeSyntheticEvent<NativeScrollEvent>) => {
    if (coasting.current) armCoastingStall();
    onScroll(e);
    // Só a rolagem da pessoa mostra as marcas; a conversa que anda sozinha não.
    if (dragging.current) { rail.current?.scrolled(); noteScroll(); }
    scrollWatch.onScroll();
  }, [onScroll, armCoastingStall, scrollWatch.onScroll]);
  const onScrollBeginDrag = useCallback(() => {
    backGestureListDragged();
    // O campo de uma página HTML da conversa fica fora do React Native, e o `keyboardDismissMode` não o solta.
    void KeyboardController.dismiss();
    clearTimeout(releaseTimer.current);
    coasting.current = false;
    dragging.current = true;
    reading.current.atEnd = false;
    rail.current?.stopWaiting();
  }, []);
  // O impulso, quando há, começa logo depois de soltar; só sem ele o gesto termina aqui.
  const onScrollEndDrag = useCallback((e: NativeSyntheticEvent<NativeScrollEvent>) => {
    onScroll(e);
    clearTimeout(releaseTimer.current);
    releaseTimer.current = setTimeout(settle, 100);
  }, [onScroll, settle]);
  const onMomentumScrollBegin = useCallback(() => {
    dragging.current = true;
    coasting.current = true;
    backGestureListGliding(true);
    armCoastingStall();
  }, [armCoastingStall]);
  const onMomentumScrollEnd = useCallback((e: NativeSyntheticEvent<NativeScrollEvent>) => {
    onScroll(e);
    settle();
  }, [onScroll, settle]);
  const onContentSizeChange = useCallback((_width: number, height: number) => {
    if (!toolGroupPausedRef.current || !Number.isFinite(height) || !(height > 0)) return;
    toolGroupMeasurement.current.height = height;
    const state = lista.current?.getState();
    if (!state || !Number.isFinite(state.scroll) || !Number.isFinite(state.scrollLength) || !(state.scrollLength > 0)) return;
    // O sinal de proximidade da lista ainda pode ser o de antes da expansão.
    const remaining = height - state.scroll - state.scrollLength;
    reading.current = { y: state.scroll, atEnd: remaining < 64 };
    setLongeDoFim(remaining > state.scrollLength);
    if (reading.current.atEnd) resumeFollowing();
  }, [resumeFollowing]);
  // A caixa de baixo muda de altura (a bandeja some no envio, o campo encolhe) e a bolha enviada
  // entra no rodapé: quem estava no fim continua no fim. Sem isto, com o teclado aberto, a bolha e
  // a resposta ficavam atrás do campo. De novo depois da medida da bolha formatada. Linha nova e
  // prévia que aparece também: com o teclado aberto, a resposta chegava atrás do campo.
  const pendingCount = pending.length;
  const rowCount = data.length;
  const hasPreview = !!visiblePreview;
  const waitingPageCount = waitingPages.length;
  useEffect(() => {
    if (dragging.current) { skippedWhileDragging.current = true; return; }
    if (!reading.current.atEnd || toolGroupPausedRef.current) return;
    const keepAtEnd = () => {
      if (dragging.current) { skippedWhileDragging.current = true; return; }
      if (reading.current.atEnd && !toolGroupPausedRef.current) void lista.current?.scrollToEnd({ animated: false });
    };
    const frame = requestAnimationFrame(keepAtEnd);
    const later = setTimeout(keepAtEnd, 250);
    return () => { cancelAnimationFrame(frame); clearTimeout(later); };
  }, [endInset, pendingCount, rowCount, hasPreview, waitingPageCount]);
  // Modal "Responder ao trecho" desta conversa: guarda o ponto ao abrir (o teclado e a bandeja mudam
  // a altura da lista enquanto ele está aberto) e volta a ele ao fechar; "Finalizar" vai ao fim.
  useEffect(() => {
    if (!sessionName) return;
    const ownKey = contextRefsKey(serverId, sessionName);
    let saved: { y: number; atEnd: boolean } | null = null;
    return useCiteDialog.subscribe((s, prev) => {
      if (s.request?.draftKey === ownKey && !prev.request) { saved = { ...reading.current }; return; }
      if (s.request || prev.request?.draftKey !== ownKey || !saved) return;
      const point = saved;
      saved = null;
      // Sem animação também no "Finalizar": o campo ganha foco logo depois e o teclado encolhe a
      // lista; com a rolagem ainda andando, a lista não estava no fim e a última mensagem ficava
      // atrás do campo de mensagem.
      const restore = () => {
        if (s.finished || point.atEnd) void lista.current?.scrollToEnd({ animated: false });
        else void lista.current?.scrollToOffset({ offset: point.y, animated: false });
      };
      requestAnimationFrame(restore);
      // De novo depois que o teclado baixa e o campo de mensagem é medido com a bandeja nova.
      setTimeout(restore, 350);
    });
  }, [serverId, sessionName]);
  // A lista só pede a parte antiga ao rolar: não pede quando a conversa não enche a tela, nem de novo quando a página que
  // chegou só tinha ferramentas escondidas (servidor que não resume) e a leitura segue no alto.
  const olderSlotHeight = useRef(0);
  const olderPage = useRef<{ loading: boolean; top?: string }>({ loading: false });
  useEffect(() => {
    const top = data[0]?.id;
    if (olderLoading && !olderPage.current.loading) olderPage.current.top = top;
    olderPage.current.loading = !!olderLoading;
    if (!hasOlder || olderLoading || olderFailed) return;
    const nothingNew = top !== undefined && olderPage.current.top === top;
    const frame = requestAnimationFrame(() => {
      const state = lista.current?.getState?.();
      if (!state || !(state.scrollLength > 0)) return;
      // O lugar vazio do aviso não conta: por ele a conversa que cabe na tela pareceria cheia.
      if (state.contentLength - olderSlotHeight.current <= state.scrollLength || (nothingNew && state.scroll < state.scrollLength)) onLoadOlder();
    });
    return () => cancelAnimationFrame(frame);
  }, [data, hasOlder, olderLoading, olderFailed, onLoadOlder]);
  const irProFim = useCallback(() => {
    stopGesture();
    if (toolGroupPausedRef.current) resumeFollowing();
    setLongeDoFim(false);
    void lista.current?.scrollToEnd({ animated: look !== 'terminal' });
  }, [stopGesture, resumeFollowing, look]);

  const elevado = hexParaRgb(theme.tokens.bg.elevated);

  return (
    <GalleryContext.Provider value={jumpRoute ? openGallery : null}>
    <RowLiveContext.Provider value={rowLive}>
    <ScrollWatch.Provider value={scrollWatch.value}>
    <AgentRunsContext.Provider value={agentData}>
    <WorkContext.Provider value={hosted}>
    <View style={styles.area} onLayout={(e) => setBoxWidth(e.nativeEvent.layout.width)} {...(messageRail ? backGestureTouch : null)}>
    {/* Leitura Folha: a folha atrás da conversa; a Solidez da folha diz quanto ela tapa o fundo. */}
    {folha !== null && elevado ? (
      <View
        pointerEvents="none"
        style={[styles.folha, { backgroundColor: `rgba(${elevado.join(',')},${folha})`, left: recuo + theme.base.space[2], right: recuo + theme.base.space[2] }]}
      />
    ) : null}
    <LegendList
      ref={lista}
      onScroll={onListScroll}
      onScrollBeginDrag={onScrollBeginDrag}
      onScrollEndDrag={onScrollEndDrag}
      onMomentumScrollBegin={onMomentumScrollBegin}
      onMomentumScrollEnd={onMomentumScrollEnd}
      onContentSizeChange={preserveExpansion ? onContentSizeChange : undefined}
      scrollEventThrottle={100}
      data={data}
      keyExtractor={keyOf}
      renderItem={renderItem}
      recycleItems={false}
      estimatedItemSize={72}
      alignItemsAtEnd={alignItemsAtEnd}
      initialScrollAtEnd
      maintainScrollAtEnd={!toolGroupPaused}
      maintainVisibleContentPosition={KEEP_FIRST_VISIBLE}
      keyboardShouldPersistTaps="handled"
      // Android: o toque longo que seleciona texto foca o TextView, e o ScrollView do RN rolava até
      // ele (requestChildFocus → scrollToChild); numa resposta mais alta que a tela a lista pulava
      // centenas de px e a seleção se estendia pelo que passou sob o dedo.
      scrollsChildToFocus={false}
      // Sem isto o teclado aberto não tinha como fechar no chat.
      keyboardDismissMode="on-drag"
      onMetricsChange={onMetricsChange}
      onStartReached={onLoadOlder}
      onStartReachedThreshold={1}
      contentContainerStyle={[styles.content, recuo > 0 && { paddingHorizontal: theme.base.space[4] + recuo }]}
      // O histórico antigo carrega pelo topo: o aviso da falha fica lá, não perto do composer.
      // O lugar do aviso fica enquanto há o que carregar: entrando e saindo a cada página, ele empurrava a conversa.
      ListHeaderComponent={
        olderLoading || (hasOlder && !olderFailed) ? (
          <View style={styles.olderLoading} onLayout={(e) => { olderSlotHeight.current = e.nativeEvent.layout.height; }}
            accessibilityElementsHidden={!olderLoading} importantForAccessibility={olderLoading ? 'auto' : 'no-hide-descendants'}>
            <View style={[styles.olderLine, !olderLoading && styles.olderIdle]}>
              <ActivityIndicator size="small" animating={!!olderLoading} hidesWhenStopped={false} />
              <Text style={styles.notice}>{m.chat_carregando_historico()}</Text>
            </View>
          </View>
        ) : olderFailed === 'failed' ? (
          <Text style={styles.gap} onPress={onLoadOlder} accessibilityRole="button">
            {m.chat_historico_antigo()}
          </Text>
        ) : olderFailed === 'unjoinable' ? (
          <Text style={styles.gap}>{m.chat_sem_historico_anterior()}</Text>
        ) : null
      }
      ListFooterComponent={
        <View style={styles.footer}>
          {/* A mensagem enviada com a sessão parada é a que abre o turno: fica acima do trabalho dele, onde a
              mensagem real vai entrar, e não pula quando ela chega. */}
          {pending.filter((p) => p.solid && !p.queue).map((p) => (
            <PendingEcho key={p.id} echo={p} route={route} sessionName={sessionName} serverId={serverId} onQuoteClick={goToQuote} />
          ))}
          {waitingPages.map((p) => (
            <HtmlPageCard key={`live-${p.page.id}`} page={p.page} sessionName={sessionName ?? ''} serverId={serverId} />
          ))}
          {/* Mesma ordem do fim da conversa na PWA: o trabalho em voo, depois o que a pessoa mandou. */}
          {ferramentaEv && look !== 'tree' ? <ToolCard use={ferramentaEv} result={null} onPress={abrirDetalhe} look={look} onExpand={preserveExpansion ? pauseForToolGroup : undefined} escrevendo /> : null}
          {visiblePreview ? <PreviewBubble text={visiblePreview} md={previewMd} streaming={working} /> : null}
          {!workHost && !computerLive && (look === 'tree' ? liveLine : thinking || (working && !ferramentaEv)) ? <PauseOffScreen><WorkingLine label={work.label} doing={doing}
            since={desde} activity={activity} thinking={thinking}
            onPress={look === 'tree' && ferramentaEv ? () => abrirDetalhe(ferramentaEv) : undefined} /></PauseOffScreen> : null}
          {subagents || projection.held.length || agentesRodando.length ? <RunningAgents held={projection.held} running={agentesRodando}
            count={subagents?.count ?? agentesRodando.length} since={subagents?.since ?? null} working={working} /> : null}
          {/* Rótulo passageiro do servidor (some sozinho em segundos): não é mensagem da conversa. */}
          {!working && stateEvent?.turn_note ? <Text style={styles.turnNote}>{stateEvent.turn_note}</Text> : null}
          {/* O eco que o painel da fila já mostra some: a mesma mensagem não aparece duas vezes. O de envio com a
              sessão parada (acima) fica: a passagem dele pela fila não aparece no painel. */}
          {pending.filter((p) => !p.queue && !p.solid && !(queuePanel && echoInQueuePanel(p.text, queuePanel))).map((p) => (
            <PendingEcho key={p.id} echo={p} route={route} sessionName={sessionName} serverId={serverId} onQuoteClick={goToQuote} />
          ))}
          {optionsSlot ?? null}
          {endInset > 0 ? <View testID="list-end-inset" style={{ height: endInset }} /> : null}
        </View>
      }
      accessibilityLabel={m.msg_aria_mensagens()}
    />
    {messageRail ? (
      <MessageRail ref={rail} messages={ownMessages} hasOlder={hasOlder && olderFailed !== 'unjoinable'} olderLoading={!!olderLoading} olderFailed={!!olderFailed}
        bottomInset={bottomInset} gap={topPadding} measure={measureRows} onJump={goToOwn} onLoadOlder={onLoadOlder} />
    ) : null}
    {coordinationEnabled && coordBeta && serverId && sessionName ? (
      <CoordinationFloat
        serverId={serverId}
        sessionName={sessionName}
        events={events}
        preview={rawPreview}
        running={turnRunning}
        automaticTurn={automaticTurn}
        bottomInset={bottomInset}
        onHeight={setCoordPillH}
        hasRightFloating={longeDoFim || Boolean(floating)}
      />
    ) : null}
    {longeDoFim || floating ? (
      <View style={[styles.corner, { bottom: bottomInset + theme.base.space[3] }]} pointerEvents="box-none">
      {floating}
      {longeDoFim ? (
      <Pressable
        onPress={irProFim}
        style={[styles.toBottom, temNovas && { borderColor: theme.tokens.accent.base }]}
        accessibilityRole="button"
        accessibilityLabel={temNovas ? m.msg_novas_abaixo() : m.msg_ir_ultima()}
      >
        <Icon name="ChevronDown" size={20} color={temNovas ? theme.tokens.accent.base : theme.tokens.text.secondary} />
        {temNovas ? <View style={[styles.novasDot, { backgroundColor: theme.tokens.accent.base, borderColor: theme.tokens.bg.base }]} /> : null}
      </Pressable>
      ) : null}
      </View>
    ) : null}
    <ToolDetailSheet ref={detail} resultOf={resultDe} callOf={callDe} sessionName={sessionName} serverId={serverId} cwd={session?.cwd} />
    {visualOpen && sessionName && serverId ? (
      <LazyVisualCompareSheet serverId={serverId} name={sessionName} ids={visualOpen.ids} index={visualOpen.index}
        onIndex={stepVisual} onClose={closeVisual} />
    ) : null}
    {sessionName && serverId ? (
      <ConversationGallery ref={gallery} events={events} serverId={serverId} sessionName={sessionName} onShowInChat={goToEvent} />
    ) : null}
    </View>
    </WorkContext.Provider>
    </AgentRunsContext.Provider>
    </ScrollWatch.Provider>
    </RowLiveContext.Provider>
    </GalleryContext.Provider>
  );
}

/** O eco de um envio no fim da conversa: é nele que a cópia que saiu do campo pousa. */
function PendingEcho({ echo, route, sessionName, serverId, onQuoteClick }: {
  echo: PendingMsg; route: string | null; sessionName?: string; serverId?: string; onQuoteClick?: (ref: QuoteRef) => void;
}) {
  const bubble = useRef<View>(null);
  return (
    <FlightDestination route={route} text={echo.text} target="chat" dim={!echo.solid && !echo.conversation} measured={bubble}
      style={[styles.pending, (echo.solid || echo.conversation) && styles.pendingSolid]}>
      <UserBubble text={echo.text} sessionName={sessionName} serverId={serverId} onQuoteClick={onQuoteClick} bubbleRef={bubble} />
    </FlightDestination>
  );
}

/** Divisor da troca de agente: a conversa seguiu noutro modelo a partir daqui. */
function HandoffLine({ event }: { event: ChatEvent }) {
  const { theme } = useUnistyles();
  const h = event.handoff ?? {};
  const from = modelDisplay(h.from_provider, h.from_model);
  const to = modelDisplay(h.to_provider, h.to_model);
  return (
    // Título e rota em linhas separadas: nome longo de modelo ou texto ampliado não passa da largura da conversa.
    <View style={styles.handoff} accessible accessibilityLabel={`${m.handoff_divider()}: ${from} → ${to}${h.images_omitted ? `. ${m.handoff_images_omitted()}` : ''}`}>
      <View style={styles.handoffRow}>
        <View style={styles.handoffRule} />
        <Icon name="RefreshCw" size={13} color={theme.tokens.text.muted} />
        <Text style={styles.handoffTitle} numberOfLines={1}>{m.handoff_divider()}</Text>
        <View style={styles.handoffRule} />
      </View>
      <View style={[styles.handoffRow, styles.handoffRoute]}>
        <ProviderGlyph provider={h.from_provider ?? ''} size={14} />
        <Text style={styles.handoffModel} numberOfLines={1}>{from}</Text>
        <Icon name="ArrowRight" size={12} color={theme.tokens.text.muted} />
        <ProviderGlyph provider={h.to_provider ?? ''} size={14} />
        <Text style={styles.handoffModel} numberOfLines={1}>{to}</Text>
      </View>
      {h.images_omitted ? <Text style={styles.handoffNote}>{m.handoff_images_omitted()}</Text> : null}
    </View>
  );
}

/** Aviso do harness no meio da conversa (interrompida, compactada); a miniatura das novidades usa o mesmo. */
export function NoticeLine({ text }: { text: string }) {
  return <Text style={styles.notice}>{text}</Text>;
}

const styles = StyleSheet.create((theme) => ({
  area: { flex: 1 },
  folha: { position: 'absolute', top: theme.base.space[2], bottom: 0, borderRadius: theme.base.radius.lg },
  // Resposta sem bolha ocupa a largura: a margem lateral é o que separa o texto da borda da tela.
  content: {
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3],
    gap: theme.base.space[2],
  },
  footer: {
    gap: theme.base.space[3],
  },
  gap: {
    fontSize: theme.base.text.xs,
    color: theme.tokens.status.warning,
    textAlign: 'center',
    minHeight: 44,
    lineHeight: 44,
  },
  notice: {
    fontSize: theme.base.text.xs,
    color: theme.tokens.text.muted,
    textAlign: 'center',
    paddingVertical: theme.base.space[1],
  },
  olderLoading: {
    justifyContent: 'center',
    minHeight: 44,
  },
  olderLine: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'center',
    gap: theme.base.space[2],
  },
  olderIdle: { opacity: 0 },
  handoff: {
    gap: theme.base.space[1],
    paddingVertical: theme.base.space[2],
  },
  handoffRow: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
  },
  handoffRoute: {
    justifyContent: 'center',
  },
  handoffRule: {
    flex: 1,
    height: 1,
    backgroundColor: theme.tokens.border.default,
  },
  handoffTitle: {
    flexShrink: 1,
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
    color: theme.tokens.text.muted,
  },
  handoffModel: {
    flexShrink: 1,
    fontSize: theme.base.text.xs,
    color: theme.tokens.text.muted,
  },
  handoffNote: {
    fontSize: theme.base.text.xs,
    color: theme.tokens.text.muted,
    textAlign: 'center',
  },
  turnNote: {
    fontSize: theme.base.text.xs,
    color: theme.tokens.status.warning,
    paddingVertical: theme.base.space[1],
  },
  pending: {
    opacity: 0.5,
  },
  pendingSolid: {
    opacity: 1,
  },
  corner: {
    position: 'absolute',
    right: theme.base.space[4],
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  toBottom: {
    width: 44,
    height: 44,
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.9),
    alignItems: 'center',
    justifyContent: 'center',
  },
  novasDot: {
    position: 'absolute',
    top: -2,
    right: -2,
    width: 10,
    height: 10,
    borderRadius: theme.base.radius.full,
    borderWidth: 2,
  },
}));
