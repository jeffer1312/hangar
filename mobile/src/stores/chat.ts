import { create } from 'zustand';
import type { StoreApi, UseBoundStore } from 'zustand';
import { registerMemoryWarningTrimmer } from '../net/memoryTrim';
import {
  getHistory,
  getHistoryDesde,
  getHistoryPage,
  getWorkDetail,
  fillCut,
  prependPage,
  openEventStreamForServer,
  baseOf,
  routeLabel,
  decidirRota,
  esquecerRota,
  UNCONFIRMED_BASE,
  prependOlder,
  mergeHistoryWithLiveRetiring,
  sameEvent,
  hasSeam,
  isAbortError,
  isNoResponse,
  isTimeoutError,
  especificidade,
  donoDaLinha,
  sendInputForServer,
  sendInputReceiptForServer,
  steerSession,
  queuedMessages,
  registrarDiag,
  parsePluginToast,
  parsePluginUi,
  applyPluginUiDelta,
  applyLiveDelta,
  type PluginSurfaces,
  parseQueuePanel,
  queueEditPayload,
  queueEditExitText,
  queueRemovedBubbleIds,
  currentQueuePanel,
  beginQueueEdit,
  canUpdateQueueEdit,
  citedRefs,
  moveTarget,
  editQueuedMessage,
  cancelQueuedMessage,
  descartarDaFila,
  steerQueuedMessage,
  reorderQueuedMessage,
  formataErro,
  composeWithContextRefs,
  splitContextRefs,
  parseCodexOutput,
  givenUpSlot,
  isInputRefusal,
  isSlashCommand,
  type ContextRef,
  addLivePage,
  parseLivePage,
  unseenLivePages,
  type LivePage,
  routeWaitMs,
  recordsPreview,
  UNANCHORED_ID,
} from '@hangar/core';
import type { ChatEvent, StateEvent, PreviewEvent, AskQuestionPayload, StatsEvent, EventSourceLike, Server, QueuePanel, QueueEdit } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { bindQueued, ECHO_SETTLE_MS, QUEUE_APPEAR_MS, reconcilePending, sameMessage, settleQueued, type PendingMsg } from '../chat/pending';
import { useServers } from './servers';
import { openingChat } from '../net/chatOpen';
import { holdDiagUploads } from '../net/diagHold';
import { clearDraft, deliveredDraft, mergeDictations, mergeRecordings, readDictation, readDraft, takeArrivedAudio, withHeldAudios, writeDraft, type ConversationDraft } from './drafts';
import { forgetLetteredPicks, parkLetteredPicks, restoreLetteredPicks } from './letteredPicks';
import { CONTROL_CONSUMED, QUEUED_INSTEAD, sendWithDelivery, type DeliveryFeedback, type QueueSendMode } from '../chat/queueDelivery';
import { hasAiConsent, requireAiConsent } from '../features/aiConsent/aiConsent';
import { reloadVisual } from '../features/visual/store';
import { WORK_PAGE, workKey, type CallLoads, type WorkDetails } from '../chat/tools/workDetail';
import type { SavedTail, StoredTail } from './chatTails';

// Store vivo do chat de UMA sessão. Histórico janelado (cauda primeiro), merge SSE com dedup por id, preview ao
// vivo full-replace, watchdog/reconexão.
//
// Watchdog: fica NO ADAPTER (mobile/src/net/sse.ts) — ele fecha o stream após 25s sem evento
// e dispara onerror; qualquer listener registrado rearma o relógio dele via wrap. Este store
// NÃO cria segundo timer de inatividade (fecharia o MESMO stream duas vezes); só registra um
// listener de 'ping' vazio pro rearmar() rodar — mesmo padrão do sessions.ts.

// Cauda da primeira carga: mesma régua da PWA (400 > _BACKFILL_LINES=200 do SSE, fecha o
// buraco do resume sem re-baixar tudo).
export const TAIL_FIRST = 400;

const SSE_RETRY_MIN_MS = 3_000;
const LOAD_RETRY_MIN_MS = 1_000;
// Quanto a primeira leitura pode falhar em silêncio antes de a tela mostrar o aviso.
const LOAD_ERROR_AFTER_MS = 5_000;
// Respostas de servidor subindo, cheio ou atrás de um proxy sem ninguém: passam sem a pessoa fazer nada.
const PASSING_STATUS = new Set([408, 429, 502, 503, 504]);
// Nos testes a soltura fecha na hora (eles conferem o fechamento logo depois); o teste da espera a liga.
let releaseGraceMs = process.env.VITEST ? 0 : 1_000;
// Nos testes o fim da conversa não é pedido; os da abertura o ligam.
let openingTail = process.env.VITEST ? 0 : 40;
// Nos testes cada evento sai na hora; os do lote o ligam.
let batchLive = !process.env.VITEST;
const NO_OPENING: ChatEvent[] = [];
// Prazo para o `queue` do retrato chegar depois de a conexão abrir.
const QUEUE_SNAPSHOT_MS = 3_000;
const SSE_RETRY_MAX_MS = 30_000;
// Reenvio maior que isto vem de cursor velho e travaria o app: a cauda é relida de uma vez.
const REPLAY_CAP = 40;
// O disco só adianta o desenho: passado isto, a leitura do servidor sai sem ele.
const TAIL_WAIT_MS = 100;
const TAIL_SAVE_MS = 2_000;
// Fila, eco e nota local não são do transcript: guardados, voltariam depois de já terem saído.
const UNSAVED_ID = /^(queued-|held:|local-)/;
// Sem a tela montada neste prazo, o toque não virou conversa aberta.
const PREOPEN_MS = 5_000;
// Ritmo do que chega ao vivo, prévia incluída: o primeiro sai na hora, o resto junta num quadro.
const LIVE_FRAME_MS = 50;
// O reenvio espera o retrato para sair inteiro; conexão que não o manda não segura a conversa além disto.
const REPLAY_HOLD_MS = 300;

// Edição da fila com as citações da mensagem: o campo mostra só o texto digitado e elas voltam na
// frente ao gravar (com elas o Atualizar vale mesmo com o campo vazio).
export type ChatQueueEdit = QueueEdit & { refs: readonly ContextRef[] };

export interface ChatState {
  draftUpdate: number;
  events: ChatEvent[];
  // Invalida a leitura incremental quando algo além de append muda o histórico.
  eventsRevision: number;
  stateEvent: StateEvent | null;
  commandOutput: Record<string, string>;
  // Prévia do bloco em voo (texto cru/markdown). Full-replace; some quando o assistant_msg
  // real chega ou quando a sessão sai de working.
  preview: string;
  previewMd: boolean;
  // Raciocínio em voo (SSE `pensamento`, Claude sem terminal) e a chamada cujo pedido ainda está
  // sendo escrito (SSE `ferramenta`). Quem os tira de cena é o bloco real do transcript; o "" do
  // servidor chega antes dele, então só agenda a saída.
  pensamento: string;
  ferramenta: { nome: string; input: Record<string, unknown> } | null;
  // Quando a virada para `working` foi vista ao vivo (ms epoch); null = aberta no meio do turno.
  turnSeen: number | null;
  askPayload: AskQuestionPayload | null;
  // Páginas do SSE `page` ainda sem o tool_result no transcript: o cartão delas espera no fim da conversa.
  livePages: readonly LivePage[];
  askOpen: boolean;
  askPiId: string | null;
  askPiDismissed: string | null;
  statusLine: string | null;
  // Faixa de estatísticas do último turno (evento SSE `stats`).
  stats: StatsEvent | null;
  pluginUi: PluginSurfaces | null;
  pluginUiError: string | null;
  loading: boolean;
  // O fim da conversa, só para desenhar enquanto `loading`: `events` continua vazio até a cauda inteira chegar.
  opening: ChatEvent[];
  error: string;
  // Carga do histórico antigo falhou ('failed' = rede/backend, tocar tenta de novo) ou veio
  // de outro transcript ('unjoinable' = sem costura, conversa truncada).
  olderFailed: '' | 'failed' | 'unjoinable';
  // Página da parte antiga em voo: o topo da lista mostra que está carregando.
  olderLoading: boolean;
  // Já chegou ao começo da conversa: o topo da lista não pede mais nada.
  olderDone: boolean;
  // Detalhe dos trechos resumidos que a pessoa abriu.
  workDetails: WorkDetails;
  // Pedido de cada chamada que a cauda trouxe cortada e a pessoa abriu.
  callLoads: CallLoads;
  // O servidor recusou o stream de vez (401/404): insistir não muda a resposta, então paramos de
  // reconectar e a tela oferece tentar de novo. Sem isto o retry seguia para sempre, calado.
  sseRecusado: boolean;
  // Ecos locais pendentes — já enviados mas ainda sem user_msg real no transcript.
  pending: PendingMsg[];
  // Fila do Hangar pelo evento `queue` (Claude e Codex); null = sem ele, o painel sai das bolhas.
  queuePanel: QueuePanel | null;
  // Mensagem da fila aberta no composer; o rascunho de antes dela fica em `savedDraft`.
  queueEdit: ChatQueueEdit | null;
  // Texto que o composer recebe quando a edição fechou por a entrada ter saído da fila (null = o rascunho guardado).
  queueEditExit: string | null;
  deliveryFeedback: DeliveryFeedback | null;
  // Uma ação da fila por vez: os botões do painel ficam desativados enquanto ela está em voo.
  queueBusy: boolean;
  queueError: string | null;
}

// Quantas mensagens o chip "mandar agora" conta: só no Kimi, cuja fila é a da TUI (promovida inteira).
// Claude e Codex (com ou sem terminal) mostram a fila no painel "Na fila", que substitui o chip.
export function filaCount(state: Pick<ChatState, 'events' | 'pending'>, provider?: string | null): number {
  if (provider !== 'kimi') return 0;
  // O eco local é o envio em voo, não fila: em idle ele acendia "1 na fila" até o POST voltar.
  return queuedMessages(state.events, provider, false).length;
}

export interface ChatApi {
  resetConversation: () => void;
  setIdentity: (identity: { jsonl?: string | null; tracked?: boolean; lifecycle_id?: string | null; provider?: string | null; headless?: boolean; bench?: boolean }) => void;
  use: UseBoundStore<StoreApi<ChatState>>;
  retain: () => void;
  release: () => void;
  loadOlder: () => void;
  // Busca as chamadas de um trecho resumido; o que já veio ou está em voo não é pedido de novo.
  loadWork: (summary: ChatEvent, more?: boolean) => void;
  // Busca inteira a chamada que veio cortada e a troca na conversa.
  loadCall: (use: ChatEvent) => void;
  send: (text: string, draftRevision?: number, mode?: QueueSendMode) => Promise<void>;
  // Recarrega o histórico depois de falha da primeira carga (o SSE segue vivo por conta
  // própria — onerror reconecta —, então retry é só a parte REST).
  retry: () => void;
  // Fundo fecha stream/timers e cancela só leituras; volta sincroniza uma vez e reabre com o cursor.
  setForeground: (active: boolean) => void;
  openAsk: (payload: AskQuestionPayload, piId?: string | null) => void;
  closeAsk: () => void;
  // A pílula da pergunta pendente: volta à folha fechada sem trocar a pergunta.
  reopenAsk: () => void;
  markAskDismissed: () => void;
  // Geração da conversa (incrementada em reset/rebind) para descartar respostas atrasadas como `steerSession`.
  generation: () => number;
  // Mostra já o que chegou ao vivo e ainda espera o quadro: quem lê `use` para decidir precisa do estado de agora.
  flushLive: () => void;
  // Resposta do "mandar agora": marca as entregues e, com a fila já baixada, tira as bolhas na hora.
  applySteer: (result: { promoted?: boolean; queued_ids?: string[] }, expectedGen?: number) => void;
  // Painel "Na fila". Entrar na edição devolve o texto do composer; toda saída dela passa por `dropQueueEdit`, que
  // deixa em `queueEditExit` o texto do campo (sem ele, o rascunho guardado).
  startQueueEdit: (id: string, draft: string) => string;
  cancelQueueEdit: () => void;
  dropQueueEdit: (text?: string) => void;
  submitQueueEdit: (text: string) => Promise<void>;
  removeQueued: (id: string) => Promise<void>;
  discardQueued: (id: string) => Promise<string | null>;
  steerQueued: (id: string) => Promise<void>;
  moveQueued: (id: string, delta: -1 | 1) => Promise<void>;
  showDeliveryFeedback: (feedback: DeliveryFeedback | null) => void;
  historyLoaded: () => boolean;
}

// Estado do app visto pelos stores que ainda vão nascer: o layout liga antes da primeira tela.
let foregroundAtual = true;
const submitting = new Set<string>();
export const isSubmitting = (serverId: string, name: string) => submitting.has(`${serverId}::${name}`);

type TailDisk = Pick<typeof import('./chatTails'), 'readTail' | 'saveTail' | 'removeTail' | 'onTailsCleared'>;
// `ids`: tudo o que a resposta trouxe; `key`: a conversa que o servidor leu, tirada do cursor.
type TailRead = Pick<SavedTail, 'etag' | 'cursor'> & { key: string | null; ids: ReadonlySet<string> };
let tails: TailDisk | null = null;
/** Liga o fim das conversas guardado no aparelho; sem ele a conversa vive só na memória. */
export function configureChatTails(disk: TailDisk | null): void {
  tails = disk;
  disk?.onTailsCleared(() => { for (const api of chats.values()) chatEviction.get(api)?.tailCleared(); });
}

// Campo que falta num dos lados não diz nada: a linha pode vir incompleta.
function conversationChange(before: ChatIdentity, now: ChatIdentity): 'agent' | 'cleared' | 'conversation' | null {
  const differs = (a?: string | null, b?: string | null) => !!a && !!b && a !== b;
  if (differs(before.provider, now.provider)) return 'agent';
  // Só o Antigravity volta a `jsonl: null` num `/clear`; nos outros a linha sem transcript é um vão passageiro.
  if (before.jsonl && now.jsonl === null && now.tracked === false && (now.provider || before.provider) === 'antigravity') return 'cleared';
  return differs(before.jsonl, now.jsonl) || differs(before.lifecycle_id, now.lifecycle_id) ? 'conversation' : null;
}

// Reabrir a sessão muda a vida e continua o mesmo transcript: ela só decide quando falta o transcript de um lado.
function storedChange(tail: ChatIdentity, now: ChatIdentity): ReturnType<typeof conversationChange> {
  return conversationChange(tail.jsonl && now.jsonl ? { ...tail, lifecycle_id: null } : tail, now);
}

// A chave sai do caminho (`session_key` no servidor): o nome do arquivo, o fim dele ou a pasta da conversa. O que não
// casar fica sem guardar.
function isTranscriptOf(jsonl: string, key: string): boolean {
  return jsonl.split(/[\\/]/).some((part) => {
    const stem = part.replace(/\.jsonl$/, '');
    return stem === key || stem.endsWith(`-${key}`);
  });
}

// A resposta da pessoa é conferida contra o que a tela mostra: pergunta e troca de estado não esperam o quadro. O
// rascunho confirmado também não: o campo regravaria como incerto um envio que já chegou.
function answerChanged(next: ChatState, shown: ChatState): boolean {
  return next.askPayload !== shown.askPayload || next.draftUpdate !== shown.draftUpdate || (next.stateEvent !== shown.stateEvent
    && (next.stateEvent?.state !== shown.stateEvent?.state || next.stateEvent?.state === 'awaiting_input'));
}

function criarChatStore(serverId: string, name: string): ChatApi {
  const shownStore = create<ChatState>(() => ({
    draftUpdate: 0,
    events: [],
    eventsRevision: 0,
    stateEvent: null,
    commandOutput: {},
    preview: '',
    previewMd: false,
    pensamento: '',
    ferramenta: null,
    turnSeen: null,
    askPayload: null,
    livePages: [],
    askOpen: false,
    askPiId: null,
    askPiDismissed: null,
    statusLine: null,
    stats: null,
    pluginUi: null,
    pluginUiError: null,
    loading: true,
    opening: NO_OPENING,
    error: '',
    olderFailed: '',
    olderLoading: false,
    olderDone: false,
    workDetails: {},
    callLoads: {},
    sseRecusado: false,
    pending: [],
    queuePanel: null,
    queueEdit: null,
    queueEditExit: null,
    deliveryFeedback: null,
    queueBusy: false,
    queueError: null,
  }));

  // Evento ao vivo é aplicado na hora em `unpublished`; só o aviso à tela espera o quadro. Assim ordem, fila, cursor e
  // confirmação seguem evento a evento, e qualquer mudança de fora do SSE leva junto o que esperava.
  let unpublished: ChatState | null = null;
  let collecting = false;
  let holdingReplay = false;
  let frameTimer: ReturnType<typeof setTimeout> | undefined;
  const publish = shownStore.setState;
  const useChatStore = {
    getState: (): ChatState => unpublished ?? shownStore.getState(),
    getInitialState: shownStore.getInitialState,
    setState(patch: Partial<ChatState> | ((state: ChatState) => Partial<ChatState>)): void {
      if (!collecting && !unpublished) { publish(patch); return; }
      const current = useChatStore.getState();
      unpublished = { ...current, ...(typeof patch === 'function' ? patch(current) : patch) };
      if (!collecting) publishLive();
    },
  };
  shownStore.setState = useChatStore.setState;

  function publishLive(): void {
    if (!unpublished) return;
    const next = unpublished;
    unpublished = null;
    publish(next, true);
  }

  function clearFrame(): void {
    clearTimeout(frameTimer);
    frameTimer = undefined;
  }

  function flushLive(): void {
    clearFrame();
    publishLive();
  }

  function publishFrame(): void {
    frameTimer = undefined;
    holdingReplay = false;
    if (!unpublished) return;
    publishLive();
    frameTimer = setTimeout(publishFrame, LIVE_FRAME_MS);
  }

  function scheduleLive(): void {
    if (!unpublished) return;
    if (answerChanged(unpublished, shownStore.getState())) publishLive();
    else if (holdingReplay) frameTimer ??= setTimeout(publishFrame, REPLAY_HOLD_MS);
    else if (frameTimer === undefined) publishFrame();
  }

  function applyLive(apply: () => void): void {
    if (!batchLive || collecting) { apply(); return; }
    collecting = true;
    try { apply(); } finally {
      collecting = false;
      scheduleLive();
    }
  }

  function replayEnded(): void {
    if (!holdingReplay) return;
    holdingReplay = false;
    clearFrame();
  }

  // internos — fora do set() para não virar proxy
  let es: EventSourceLike | null = null;
  let lastEventId: string | null = null;
  // Cursor que veio com o histórico: conexão que parte dele ainda precisa provar que segue na mesma conversa.
  let historyCursor: string | null = null;
  let etag: string | null = null;
  // Último evento que a tela tinha ao conectar sem cursor do SSE, enquanto não há prova de que o reenvio o alcançou.
  let unprovenAfter: string | null = null;
  // Espera própria da releitura que falha: `retryDelay` volta ao mínimo a cada conexão aberta.
  let gapRetryDelay = SSE_RETRY_MIN_MS;
  let foreground = foregroundAtual;
  // Com base carregada a volta pede só a cauda; sem ela (primeira carga falhou, reset) recarrega tudo.
  let baseLoaded = false;
  let replaceOnHistory = false;
  let loadRetryTimer: ReturnType<typeof setTimeout> | undefined;
  let loadErrorTimer: ReturnType<typeof setTimeout> | undefined;
  // A falha mais recente: é ela que o aviso explica quando o prazo vence.
  let lateLoadError = () => {};
  let loadFailures = 0;
  // Conversa trocada: os ids guardados por envio anterior a isto eram da outra.
  let resetAt = 0;
  let convGen = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  // Conexão aberta sem o evento `queue` no retrato (a sessão voltou ao Python): a lista antiga do servidor sai.
  let queueAbsentTimer: ReturnType<typeof setTimeout> | undefined;
  let retryDelay = SSE_RETRY_MIN_MS;
  // Decisão de rota que termina depois de outra abertura (ou de soltar a tela) não reabre nada.
  let sseAttempt = 0;
  let alive = false;
  let refs = 0;
  let identity: ChatIdentity | undefined;
  // O fim da conversa lido do aparelho, até a cauda do servidor chegar; `undefined` = ainda não procurado.
  let stored: StoredTail | null | undefined;
  // O que já foi interpretado dele: o fim primeiro, o resto em fatias.
  let storedEvents: ChatEvent[] = [];
  // Da última cauda aplicada, tudo da mesma resposta: `etag` e `historyCursor` são zerados separados.
  let tailRead: TailRead | null = null;
  // O que já está no disco: só os eventos gravados, para não segurar a conversa inteira.
  let saved: { events: ChatEvent[]; read: TailRead | null } | null = null;
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  // A conversa já estava no aparelho quando a tela abriu: desenhada antes da resposta do servidor.
  let openedWarm = false;
  let releaseTimer: ReturnType<typeof setTimeout> | null = null;
  const chatKey = `${serverId}::${name}`;
  function teardown() {
    releaseTimer = null;
    flushLive();
    alive = false;
    histGen++;
    sseAttempt++;
    histAbort?.abort();
    // Antes de `dropOlder`: é ele que esquece quais eventos vieram por página.
    saveTail();
    dropOlder();
    es?.close();
    es = null;
    clearTimeout(retryTimer);
    forgetLoadFailure();
    clearTimeout(queueAbsentTimer);
    showDeliveryFeedback(null);
    // Poda páginas antigas de conversas inativas para não reter transcripts inteiros na RAM.
    const cur = useChatStore.getState();
    if (cur.events.length > INACTIVE_EVENT_CAP && cur.pending.length === 0 && !cur.queueBusy && !submitting.has(chatKey)) {
      publishEvents(cur.events.slice(-INACTIVE_EVENT_CAP), 'rebuild', { olderDone: false, olderFailed: '' });
    } else if (cur.olderFailed) useChatStore.setState({ olderFailed: '' });
    evictInactiveChats();
    // Soltar a tela fecha leituras; POST, ecos e identidade continuam na origem.
  }
  // Uma geração por carga: resposta velha nunca cai na sessão nova (padrão do Chat.svelte).
  let histGen = 0;
  let histAbort: AbortController | null = null;
  // O que a tela tinha quando a leitura em curso começou; vazio sem leitura.
  let shownBefore = new Set<ChatEvent>();
  const readEnded = (shown: Set<ChatEvent>) => { if (shownBefore === shown) shownBefore = new Set(); };
  // A página antiga tem cancelamento próprio: a sincronia da cauda não a corta; o fundo e o fechamento cortam.
  let olderAbort: AbortController | null = null;
  // Cortada pelo fundo: a volta retoma, porque a lista só pede o topo de novo quando o conteúdo muda.
  let olderResume = false;
  // Ids que vieram por página: na troca da lista pela cauda eles são passado, nunca "ao vivo". Por id, porque o SSE
  // troca o objeto de um evento que muda.
  const olderIds = new Set<string>();
  // Índice id->posição: o SSE re-emite o transcript inteiro a cada reconexão; Map = dedup O(1)
  // em vez de findIndex O(n) por evento (O(n²) por reconexão congelava a PWA em conversa longa).
  const idIndex = new Map<string, number>();
  // Maior posição do transcript (`<stem>:<offset>` do SSE) já aplicada e o horário mais novo dela: cursor velho
  // reenvia o começo da conversa, e o que a tela não tem não pode cair no fim.
  let applied: { stem: string; offset: number; reported?: boolean } | null = null;
  // Começo de conexão: o reenvio de cursor velho vem aqui, antes de a conexão alcançar a posição aplicada.
  let catchingUp = true;
  // Só mensagens com texto participam do dedup; append comum não relê o histórico.
  const queuedTexts = new Map<number, string>();
  const realTexts = new Map<number, string>();
  const retiredQueuedIds = new Set<string>();
  // Fonte da prévia no último frame (md/full): a monotonicidade só vale DENTRO da mesma fonte.
  let previewMd = false;
  let previewFull = false;
  let pendingSeq = 0;
  let prevState: string | null = null;
  // O fim do turno chega antes do bloco real pelo tail do .jsonl: apagar a prévia na hora abria um
  // buraco e a bolha voltava. Sair de working só agenda; o timer vence se o bloco nunca vier.
  let previewDropTimer: ReturnType<typeof setTimeout> | undefined;
  let pensamentoTimer: ReturnType<typeof setTimeout> | undefined;
  let ferramentaTimer: ReturnType<typeof setTimeout> | undefined;
  let queueErrorTimer: ReturnType<typeof setTimeout> | undefined;
  let deliveryFeedbackTimer: ReturnType<typeof setTimeout> | undefined;
  const pluginToastsSeen = new Set<string>();

  function limparPreview(): void {
    clearTimeout(previewDropTimer);
    previewDropTimer = undefined;
    previewMd = false;
    previewFull = false;
    useChatStore.setState({ preview: '', previewMd: false });
  }
  function dropPreviewSoon(): void {
    if (previewDropTimer !== undefined || !useChatStore.getState().preview) return;
    previewDropTimer = setTimeout(limparPreview, 5000);
  }
  function cancelPreviewDrop(): void {
    clearTimeout(previewDropTimer);
    previewDropTimer = undefined;
  }
  function limparPensamento(): void {
    clearTimeout(pensamentoTimer);
    pensamentoTimer = undefined;
    useChatStore.setState({ pensamento: '' });
  }
  function limparFerramenta(): void {
    clearTimeout(ferramentaTimer);
    ferramentaTimer = undefined;
    useChatStore.setState({ ferramenta: null });
  }

  function indexText(ev: ChatEvent, i: number) {
    queuedTexts.delete(i);
    realTexts.delete(i);
    if (ev.kind === 'user_msg' && ev.text) {
      (ev.id.startsWith('queued-') ? queuedTexts : realTexts).set(i, ev.text);
    }
  }

  function rebuildIndex(events: ChatEvent[]) {
    idIndex.clear();
    queuedTexts.clear();
    realTexts.clear();
    for (let i = 0; i < events.length; i++) {
      idIndex.set(events[i].id, i);
      indexText(events[i], i);
    }
  }

  function publishEvents(events: ChatEvent[], change: 'append' | 'replace' | 'rebuild' = 'rebuild', patch: Partial<ChatState> = {}) {
    const current = useChatStore.getState();
    const changed = events !== current.events || change === 'replace';
    if (changed && change === 'rebuild') rebuildIndex(events);
    useChatStore.setState({ ...patch, events,
      eventsRevision: current.eventsRevision + (changed && change !== 'append' ? 1 : 0) });
  }

  function aplicarEvents(events: ChatEvent[], confirm = true) {
    if (retiredQueuedIds.size) events = events.filter((e) => !retiredQueuedIds.has(e.id));
    const order = new Map(events.map((e, i) => [e.id, i]));
    const pending = events.reduce((p, e) => reconcilePending(p, e, order), useChatStore.getState().pending);
    publishEvents(events, 'rebuild', { pending });
    if (confirm) confirmSubmission(events);
  }

  // A conversa pode confirmar com o POST em voo; sem isto, a queda seguinte viraria erro de mensagem entregue.
  let confirmedSend: string | null = null;

  // Envio incerto que a conversa já mostra chegou: o aviso sai, e o texto devolvido ao campo também.
  function confirmSubmission(events: readonly ChatEvent[]): boolean {
    let draft: ConversationDraft | null;
    try { draft = readDraft(serverId, name); } catch { return false; }
    const sent = draft?.submission;
    if (!draft || !sent || sent.status !== 'unknown' || sent.startedAt === undefined) return false;
    // Folga para o relógio do celular adiantado em relação ao servidor.
    const since = sent.startedAt / 1000 - 30;
    // A fala do Claude vem sem horário (só a entrega pela fila tem): vale quando o envio marcou `untimed`, com a igual
    // de antes em seenIds, e na mesma conversa; o histórico mais antigo nunca passa por aqui.
    const arrived = events.some((e) => e.kind === 'user_msg' && !e.id.startsWith('queued-') && !sent.seenIds?.includes(e.id)
      && (e.ts == null ? !!sent.untimed && sent.startedAt! > resetAt : e.ts >= since) && !!e.text && sameMessage(sent.text, e.text));
    // Com o agente trabalhando, a mensagem entregue espera no painel "Na fila" antes de virar fala na conversa.
    const live = useChatStore.getState();
    const queued = !arrived && currentQueuePanel(live.queuePanel, live.events).entries.some((q) => !sent.seenIds?.includes(`queued-${q.id}`)
      && q.ts != null && q.ts >= since && sameMessage(sent.text, q.text));
    if (!arrived && !queued) return false;
    // Sem gravar, o aviso fica: é o lado seguro.
    try { settleDelivered(serverId, name, draft); } catch { return false; }
    confirmedSend = sent.text;
    return true;
  }

  // Destino desta conversa, nunca o servidor ativo: sem ele nenhuma leitura cai em outra máquina.
  function destino(): Server | undefined {
    return useServers.getState().servers.find((s) => s.id === serverId);
  }

  function novaLeitura(): { g: number; signal: AbortSignal } {
    flushLive();
    histGen++;
    histAbort?.abort();
    histAbort = new AbortController();
    clearTimeout(loadRetryTimer);
    return { g: histGen, signal: histAbort.signal };
  }

  function forgetLoadFailure(): void {
    clearTimeout(loadRetryTimer);
    clearTimeout(loadErrorTimer);
    loadErrorTimer = undefined;
    loadFailures = 0;
  }

  // A pessoa pediu ou voltou à tela: o aviso da tentativa anterior dá lugar ao carregando.
  function startLoadOver(): void {
    forgetLoadFailure();
    if (!baseLoaded && useChatStore.getState().error) useChatStore.setState({ error: '', loading: true });
  }

  function showLoadError(error: string): void {
    clearTimeout(loadErrorTimer);
    loadErrorTimer = undefined;
    useChatStore.setState({ error, loading: false, opening: NO_OPENING });
  }

  /** `answered`: o histórico chegou inteiro, e a falha é do app ao montá-lo; ler de novo daria no mesmo. */
  function loadFailed(err: unknown, answered: boolean): void {
    const { status, code } = (err ?? {}) as { status?: number; code?: string };
    const raw = err instanceof Error ? err.message : m.chat_nao_carregou_historico();
    const target = destino();
    const unproven = code === 'server_identity_unconfirmed';
    const passing = !!target && !answered && !(err instanceof SyntaxError)
      && (status === undefined || unproven || PASSING_STATUS.has(status));
    const report = () => {
      if (target) registrarDiag({ evento: 'chat.sincronia_falhou', nivel: 'erro', tela: 'chat', detalhe: raw }, target.baseUrl);
    };
    // Releitura de conversa que já está na tela: ela continua válida.
    if (baseLoaded) report();
    else if (isTimeoutError(err)) showLoadError(m.chat_historico_sem_resposta());
    else if (!passing) showLoadError(raw);
    else {
      lateLoadError = () => {
        showLoadError(unproven ? raw : m.chat_carga_tentando());
        // A tela troca o texto técnico pelo simples: o motivo fica no diário.
        report();
      };
      if (!useChatStore.getState().error) loadErrorTimer ??= setTimeout(() => lateLoadError(), LOAD_ERROR_AFTER_MS);
    }
    // Na troca de harness o SSE só abre depois do histórico novo: sem esta nova leitura, nada mais reconecta.
    if (!passing && !replaceOnHistory) { loadFailures = 0; return; }
    loadRetryTimer = setTimeout(sincronizar, Math.min(LOAD_RETRY_MIN_MS * 2 ** loadFailures, SSE_RETRY_MAX_MS));
    loadFailures++;
  }

  function tailEvents(): ChatEvent[] {
    return useChatStore.getState().events.filter((event) => !olderIds.has(event.id) && !UNSAVED_ID.test(event.id)).slice(-TAIL_FIRST);
  }

  const readOf = (r: { eventos: ChatEvent[]; etag: string | null; cursor?: string }, trustCursor = true): TailRead => ({
    etag: r.etag, cursor: trustCursor ? r.cursor ?? null : null, key: wirePosition(r.cursor)?.stem ?? null, ids: new Set(r.eventos.map((event) => event.id)) });

  function saveTail(atOnce = false): void {
    clearTimeout(saveTimer);
    const jsonl = identity?.jsonl;
    const read = tailRead;
    // No `/clear`, a lista e a conexão trocam de conversa em momentos diferentes: só grava com as duas na mesma.
    if (!tails || !baseLoaded || replaceOnHistory || !jsonl || !read?.key || !isTranscriptOf(jsonl, read.key) || identity?.bench) return;
    const kept = tailEvents();
    const before = saved;
    if (!kept.length || (before?.read === read && before.events.length === kept.length && kept.every((event, i) => event === before.events[i]))) return;
    // O 304 confirma a resposta: bolha que ficou de fora ou evento que chegou depois já fazem outra lista.
    const own = useChatStore.getState().events.filter((event) => !olderIds.has(event.id));
    const from = own.findIndex((event) => read.ids.has(event.id));
    const whole = from >= 0 && own.slice(from).every((event) => read.ids.has(event.id) && !UNSAVED_ID.test(event.id));
    void tails.saveTail(serverId, name, { jsonl, provider: identity?.provider, lifecycle_id: identity?.lifecycle_id, key: read.key,
      etag: whole ? read.etag : null, cursor: whole ? read.cursor : null, events: kept }, atOnce)
      .then((done) => { if (done) saved = { events: kept, read }; });
  }

  // A resposta vazia, ou sem nada do que está no aparelho: aquela cópia é de outra conversa ou ficou para trás.
  function dropUnrelated(tail: ChatEvent[], kept: ChatEvent[]): void {
    if (tail.length && hasSeam(tail, kept)) return;
    saved = null;
    tails?.removeTail(serverId, name);
  }

  function saveTailSoon(): void {
    clearTimeout(saveTimer);
    if (tails) saveTimer = setTimeout(() => saveTail(), TAIL_SAVE_MS);
  }

  // Outra conversa, ou nenhuma: o que está no aparelho não vale mais.
  function forgetTail(): void {
    clearTimeout(saveTimer);
    stored = tailRead = saved = null;
    storedEvents = [];
    tails?.removeTail(serverId, name);
  }

  function showStored(): void {
    const { loading, opening } = useChatStore.getState();
    if (stored && loading && !opening.length) useChatStore.setState({ opening: storedEvents });
  }

  // Atrasada, a leitura do disco ainda desenha, se nada chegou antes.
  async function findStored(disk: TailDisk): Promise<void> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const reading = disk.readTail(serverId, name).then((tail) => {
      if (stored !== undefined) return;
      stored = tail;
      if (!tail) return;
      if (identity && storedChange(tail, identity)) { forgetTail(); return; }
      storedEvents = tail.end;
      showStored();
      void tail.all.then((events) => {
        if (stored !== tail) return;
        if (!events) { stored = null; return; }
        storedEvents = events;
        const { loading, opening } = useChatStore.getState();
        if (!loading || !opening.length) return;
        // O que está na tela pode ter vindo do servidor antes do disco: sem nada em comum, é outra conversa ou ficou longe.
        if (hasSeam(opening, events)) useChatStore.setState({ opening: prependPage(events, opening) });
        else stored = null;
      });
    });
    await Promise.race([reading, new Promise<void>((resolve) => { timer = setTimeout(resolve, TAIL_WAIT_MS); })]);
    clearTimeout(timer);
  }

  // A chamada inteira do aparelho pode ter sido regravada no servidor: só completa a cortada o que veio dele agora.
  function notStored(events: ChatEvent[]): ChatEvent[] {
    const disk = new Set(storedEvents);
    return events.filter((event) => !disk.has(event));
  }

  async function readOpening(g: number, signal: AbortSignal, target: Server): Promise<void> {
    try {
      const read = await getHistory(name, openingTail, signal, undefined, target, true);
      if (g !== histGen || !useChatStore.getState().loading) return;
      const shown = useChatStore.getState().opening;
      const filled = fillCut(read, notStored(shown));
      const joins = filled.length > 0 && hasSeam(filled, shown);
      // Nada em comum: o que o aparelho guardou é de outra conversa ou ficou longe demais.
      if (!joins) stored = null;
      const opening = joins ? prependPage(shown, filled) : filled;
      // O servidor respondeu: o aviso não pode cobrir o que acabou de aparecer.
      if (opening.length) {
        clearTimeout(loadErrorTimer);
        loadErrorTimer = undefined;
      }
      useChatStore.setState({ opening });
    } catch {
      // A leitura da cauda inteira, que corre junto, é quem mostra a falha.
    }
  }

  async function loadHistory(): Promise<void> {
    const { g, signal } = novaLeitura();
    const replacing = replaceOnHistory;
    const cachedEvents = shownBefore = new Set(useChatStore.getState().events);
    let answered = false;
    try {
      const target = destino();
      if (!target) throw new Error(m.chat_servidor_removido());
      // Pedida antes, para não esperar a banda da grande.
      if (openingTail && useChatStore.getState().loading) void readOpening(g, signal, target);
      if (tails && stored === undefined && !baseLoaded && !cachedEvents.size) {
        await findStored(tails);
        if (g !== histGen) return;
      } else showStored();
      const known = stored;
      const ask = (validator: string | null) => getHistoryDesde(name, TAIL_FIRST, validator, signal, undefined, target, true);
      let answer = await ask(known?.etag ?? null);
      let unchanged: ChatEvent[] | null = null;
      if (answer === 'igual' && known) {
        unchanged = await known.all;
        if (g !== histGen) return;
        // O arquivo estava estragado depois do cabeçalho: o 304 não tem o que confirmar.
        if (!unchanged) answer = await ask(null);
      }
      answered = true;
      if (g !== histGen) return;
      // Nada mudou desde a leitura guardada: os eventos e o cursor são os dela, e só por isso o cursor vale.
      const r = unchanged && known ? { eventos: unchanged, etag: known.etag, cursor: known.cursor ?? undefined } : answer;
      if (r === 'igual') throw new Error(m.chat_nao_carregou_historico());
      // A chamada aberta antes de a cauda chegar já está inteira.
      const shownOpening = useChatStore.getState().opening;
      const tail = fillCut(r.eventos, unchanged ? shownOpening : notStored(shownOpening));
      if (!unchanged) dropUnrelated(r.eventos, storedEvents);
      replaceOnHistory = false;
      for (const event of useChatStore.getState().events) if (olderIds.has(event.id)) cachedEvents.add(event);
      olderIds.clear();
      // O SSE continua chegando durante o GET, inclusive logo após /clear ou troca de harness.
      const base = replacing
        ? useChatStore.getState().events.filter((event) => !cachedEvents.has(event))
        : useChatStore.getState().events;
      const merged = mergeHistoryWithLiveRetiring(tail, base,
        { cachedEvents: replacing ? new Set() : cachedEvents, removedIds: retiredQueuedIds, retireQueuedFromCurrent: true });
      for (const id of merged.retired) retiredQueuedIds.add(id);
      aplicarEvents(tail.length ? merged.events : base.filter((event) => replacing || !cachedEvents.has(event)));
      etag = r.etag;
      resumeAfter(r.cursor);
      baseLoaded = true;
      stored = null;
      storedEvents = [];
      if (unchanged && known) {
        // A lista ainda pode não ter chegado: com a identidade do guardado, ela não relê tudo, e diferente reinicia. A vida
        // fica para ela: reabrir a sessão muda a vida e mantém o transcript que o 304 confirmou.
        identity = { ...identity, jsonl: identity?.jsonl || known.jsonl, provider: identity?.provider || known.provider };
        tailRead = { ...readOf(r), key: known.key };
        saved = { events: tailEvents(), read: tailRead };
      } else {
        tailRead = readOf(r);
        saveTailSoon();
      }
      forgetLoadFailure();
      useChatStore.setState({ error: '', olderFailed: '', olderDone: false });
      // Histórico antigo NÃO vem automático (diferente da PWA): entra sob demanda no
      // loadOlder(), chamado pelo onStartReached da lista — menos banda em link móvel.
      useChatStore.setState({ loading: false, opening: NO_OPENING });
    } catch (err) {
      if (isAbortError(err) || g !== histGen || !alive) return;
      if ((err as { status?: number } | null)?.status === 404) forgetTail();
      loadFailed(err, answered);
    } finally { readEnded(cachedEvents); }
  }

  // Volta do fundo: com costura a cauda do servidor acerta a ordem e a fila; sem costura ela vira a
  // verdade, e o antigo volta pelo loadOlder.
  function applyTail(tail: ChatEvent[], cachedEvents: Set<ChatEvent>, edge: string | null): void {
    const atual = useChatStore.getState().events;
    for (const event of atual) if (olderIds.has(event.id)) cachedEvents.add(event);
    if (!tail.length) {
      lastEventId = null;
      applied = null;
      olderIds.clear();
      aplicarEvents(atual.filter(event => !cachedEvents.has(event)));
      useChatStore.setState({ olderFailed: '', olderDone: false });
      return;
    }
    const shown = new Set(atual.map((event) => event.id));
    const returned = new Set(tail.map((event) => event.id));
    // A cauda nem chega ao que a tela tinha antes do reenvio: costurar por ele deixaria o buraco no meio.
    const gap = edge !== null && !returned.has(edge);
    if (!atual.length || gap || !hasSeam(tail, atual)) {
      // Lista trocada pela cauda: o cursor antigo reenviaria o buraco DEPOIS dela, fora de ordem.
      lastEventId = null;
      applied = null;
      olderIds.clear();
      const merged = mergeHistoryWithLiveRetiring(tail, atual,
        { cachedEvents, removedIds: retiredQueuedIds, retireQueuedFromCurrent: true, dropStaleQueued: gap });
      for (const id of merged.retired) retiredQueuedIds.add(id);
      // No buraco, o que já estava na tela só fica se o servidor o devolveu: a sobra viraria cursor da parte antiga.
      // Sai depois da junção, onde a bolha que sumiu ainda é a dona da mensagem real de mesmo texto.
      const had = new Set([...cachedEvents].map((event) => event.id));
      aplicarEvents(gap ? merged.events.filter((event) => returned.has(event.id) || !had.has(event.id)) : merged.events);
      if (gap) clearLiveAfterShown(useChatStore.getState().events, shown);
      useChatStore.setState({ olderFailed: '', olderDone: false });
      return;
    }
    // A costura põe na ordem do servidor o que faltou no meio e acerta a fila que mudou com o app no fundo.
    const merged = mergeHistoryWithLiveRetiring(tail, atual,
      { cachedEvents, removedIds: retiredQueuedIds, retireQueuedFromCurrent: true, dropStaleQueued: true });
    for (const id of merged.retired) retiredQueuedIds.add(id);
    // Um lote só: evento a evento, o caminho do SSE descarta a bolha da fila com o texto de uma mensagem antiga.
    // O eco pendente só se reconcilia com o que chegou agora: uma mensagem antiga de mesmo texto não confirma o envio
    // novo. O que entrou tem os efeitos da chegada pelo SSE.
    const events = merged.events.filter((e) => !retiredQueuedIds.has(e.id));
    const appended = atual.every((event, i) => events[i] === event);
    if (appended && events.length === atual.length) return;
    const arrived = events.filter((e) => !shown.has(e.id));
    const order = new Map(events.map((e, i) => [e.id, i]));
    if (appended) rebuildIndex(events);
    publishEvents(events, appended ? 'append' : 'rebuild', { pending: arrived.reduce((p, e) => reconcilePending(p, e, order), useChatStore.getState().pending) });
    confirmSubmission(arrived);
    for (const ev of arrived) {
      const pending = useChatStore.getState().pending;
      const bound = pending.length && useChatStore.getState().queuePanel ? bindQueued(pending, ev) : pending;
      if (bound !== pending) { useChatStore.setState({ pending: bound }); settleEcho(ev.id); }
      if (edge === null) clearLiveFor(ev);
    }
    if (edge !== null) clearLiveAfterShown(events, shown);
  }

  // `trustCursor` falso na leitura que substitui um reenvio longo: se o cursor dela também for velho, o reenvio recomeçaria.
  async function syncTail(trustCursor = true): Promise<void> {
    const { g, signal } = novaLeitura();
    const cachedEvents = shownBefore = new Set(useChatStore.getState().events);
    const target = destino();
    try {
      if (!target) throw new Error(m.chat_servidor_removido());
      const r = await getHistoryDesde(name, TAIL_FIRST, etag, signal, undefined, target, true);
      if (g !== histGen || !alive) return;
      const edge = unprovenAfter;
      unprovenAfter = null;
      if (r === 'igual') return;
      etag = r.etag;
      applyTail(r.eventos, cachedEvents, edge);
      if (trustCursor) resumeAfter(r.cursor);
      dropUnrelated(r.eventos, saved?.events ?? []);
      tailRead = readOf(r, trustCursor);
      saveTailSoon();
    } catch (err) {
      if (isAbortError(err) || g !== histGen || !alive) return;
      if ((err as { status?: number } | null)?.status === 404) forgetTail();
      // A conversa na tela continua válida e o SSE reabre com o cursor; a falha fica no diário.
      if (target) registrarDiag({ evento: 'chat.sincronia_falhou', nivel: 'erro', tela: 'chat',
        detalhe: err instanceof Error ? err.message : String(err) }, target.baseUrl);
    } finally { readEnded(cachedEvents); }
  }

  function sincronizar(trustCursor = true): void {
    if (!alive || !foreground) return;
    const load = baseLoaded ? syncTail(trustCursor) : loadHistory();
    const g = histGen;
    void load.then(() => {
      // Da segunda falha seguida em diante, a conexão já tem a própria espera: abrir a cada leitura a atropelaria, e cortaria a
      // decisão da rota no meio.
      if (alive && foreground && g === histGen && !es && !replaceOnHistory && loadFailures < 2 && !useChatStore.getState().sseRecusado) connectSSE();
      if (olderResume && alive && foreground && g === histGen) { olderResume = false; loadOlder(); }
    });
  }

  // A parte antiga sobe em páginas, como no desktop: o transcript inteiro de uma conversa longa travava o celular.
  // Com cada trecho de ferramentas resumido: páginas só de chamadas não traziam conversa nenhuma ao subir.
  // Cada item pode resumir dezenas de ferramentas: página maior fazia o servidor ler centenas de MB.
  const OLDER_PAGE = 100;
  function loadOlder(): void {
    const { loading, olderLoading, olderFailed, olderDone } = useChatStore.getState();
    // Durante a carga a lista já está na tela com só o fim da conversa: a página sairia de um cursor que vai mudar.
    if (loading || olderLoading || olderDone || olderFailed === 'unjoinable' || !alive || !foreground) return;
    const target = destino();
    const cursor = pageCursor(useChatStore.getState().events);
    if (!target || !cursor) return;
    const abort = new AbortController();
    olderAbort = abort;
    useChatStore.setState({ olderLoading: true });
    void readOlder(target, cursor, abort.signal).then((again) => {
      // Cortada por `stopOlder`, que já desligou o indicador: a página nova, se houver, é dona dele.
      if (olderAbort !== abort) return;
      olderAbort = null;
      useChatStore.setState({ olderLoading: false });
      if (again) loadOlder();
    });
  }

  // A bolha da fila pode existir só no aparelho: o servidor não a acharia, e o cursor cairia no histórico inteiro.
  function pageCursor(events: readonly ChatEvent[]): string | undefined {
    return events.find((event) => !event.id.startsWith('queued-'))?.id;
  }

  // Conversa nova: a página em voo era da anterior.
  function dropOlder(): void {
    stopOlder(false);
    olderResume = false;
    olderIds.clear();
    workAbort.abort();
    workAbort = new AbortController();
    useChatStore.setState({ workDetails: {}, callLoads: {} });
  }

  // Um pedido por vez: cada um relê a conversa inteira no servidor.
  let workQueue: Promise<void> = Promise.resolve();
  // Cortado quando a conversa muda ou a tela fecha: o que esperava na fila não é mais pedido.
  let workAbort = new AbortController();
  function askDetail(from: string, to: string, limit: number, place: (events: ChatEvent[]) => void, failed: () => void): void {
    const { signal } = workAbort;
    workQueue = workQueue.then(async () => {
      if (signal.aborted) return;
      const target = destino();
      try {
        if (!target) throw new Error(m.chat_servidor_removido());
        const events = await getWorkDetail(name, from, to, limit, signal, target);
        if (!signal.aborted) place(events);
      } catch (err) {
        if (signal.aborted) return;
        if (target) registrarDiag({ evento: 'chat.work_detail_failed', nivel: 'erro', tela: 'chat',
          detalhe: err instanceof Error ? err.message : String(err) }, target.baseUrl);
        failed();
      }
    });
  }

  function loadWork(summary: ChatEvent, more = false): void {
    const to = summary.work?.to;
    const key = workKey(summary);
    const known = useChatStore.getState().workDetails[key];
    if (!to || known?.state === 'loading' || (known?.state === 'ready' && !more)) return;
    const got = known?.events ?? [];
    const last = got.findLast((event) => event.kind !== 'tool_result')?.id;
    const put = (detail: WorkDetails[string]) => useChatStore.setState((s) => ({ workDetails: { ...s.workDetails, [key]: detail } }));
    put({ state: 'loading', events: got });
    // A parte seguinte começa no último item já recebido, que vem repetido.
    askDetail(last ?? summary.id, to, last ? WORK_PAGE + 1 : WORK_PAGE, (page) => {
      const ids = new Set(got.map((event) => event.id));
      put({ state: 'ready', events: [...got, ...page.filter((event) => !ids.has(event.id))] });
    }, () => put({ state: 'failed', events: got }));
  }

  function loadCall(use: ChatEvent): void {
    if (useChatStore.getState().callLoads[use.id] === 'loading') return;
    const put = (state?: CallLoads[string]) => {
      const { [use.id]: _, ...rest } = useChatStore.getState().callLoads;
      useChatStore.setState({ callLoads: state ? { ...rest, [use.id]: state } : rest });
    };
    put('loading');
    askDetail(use.id, use.id, 1, (call) => {
      const { events, opening } = useChatStore.getState();
      const got = new Set(call.filter((event) => event.tool_use_id === use.tool_use_id).map((event) => event.id));
      // Sem a chamada pedida, ou sem o resultado que veio cortado, a linha continuaria esperando.
      const shown = [...events, ...opening];
      const waiting = shown.filter((event) => event.lite && event.tool_use_id === use.tool_use_id);
      // Fora da conversa não há onde pôr a inteira: a folha ainda aberta pediria de novo sem parar.
      if (!shown.some((event) => event.id === use.id) || [use, ...waiting].some((event) => !got.has(event.id))) throw new Error('work_detail_unavailable');
      placeWhole(call);
      put();
    }, () => put('failed'));
  }

  function placeWhole(call: ChatEvent[]): void {
    const { events, opening } = useChatStore.getState();
    const next = fillCut(events, call);
    const patch = { opening: fillCut(opening, call) };
    if (next === events) { useChatStore.setState(patch); return; }
    // Uma leitura em curso separa o que já estava na tela pelo objeto: o trocado continua sendo o de antes, não um que chegou ao vivo.
    next.forEach((event, i) => { if (event !== events[i] && shownBefore.has(events[i])) shownBefore.add(event); });
    publishEvents(next, 'replace', patch);
  }

  // `resume`: cortada pelo fundo, a volta pede de novo.
  function stopOlder(resume: boolean): void {
    if (!olderAbort) return;
    olderAbort.abort();
    olderAbort = null;
    olderResume = resume;
    useChatStore.setState({ olderLoading: false });
  }

  // `true` = o começo da tela mudou enquanto a página vinha: pedir de novo pelo primeiro evento de agora.
  async function readOlder(target: Server, cursor: string, signal: AbortSignal): Promise<boolean> {
    try {
      const page = await getHistoryPage(name, cursor, OLDER_PAGE, signal, target);
      if (!alive || signal.aborted) return false;
      if (page === null || page === 'cursor-missing') return await loadWholeOlder(target, signal, cursor);
      const events = useChatStore.getState().events;
      if (pageCursor(events) !== cursor) return true;
      if (!page.length) {
        useChatStore.setState({ olderFailed: '', olderDone: true });
        return false;
      }
      const merged = prependPage(page, events);
      // Página só com o que a tela já tem: a ordem dela diverge da do servidor, e só o histórico inteiro costura.
      if (merged === events) return await loadWholeOlder(target, signal, cursor);
      for (const event of merged.slice(0, merged.length - events.length)) olderIds.add(event.id);
      aplicarEvents(merged, false);
      useChatStore.setState({ olderFailed: '', olderDone: page.length < OLDER_PAGE });
    } catch {
      // O fundo e o fechamento cortam pelo `signal`; o teto de 45 s também chega como abort, e esse é falha.
      if (alive && !signal.aborted) useChatStore.setState({ olderFailed: 'failed' });
    }
    return false;
  }

  // Servidor sem o cursor (versão anterior) ou evento que saiu do transcript: o histórico inteiro, costurado pela tela.
  // `true` = o começo da tela mudou durante a leitura, como em `readOlder`.
  function loadWholeOlder(target: Server, signal: AbortSignal, cursor: string): Promise<boolean> {
    return getHistory(name, undefined, signal, undefined, target).then((full) => {
      if (!alive || signal.aborted) return false;
      const events = useChatStore.getState().events;
      if (pageCursor(events) !== cursor) return true;
      const merged = prependOlder(full, events);
      // null tem dois motivos: "já temos desde o começo" (feliz, calado) ou sem costura
      // (transcript trocado no meio do voo -> avisa).
      if (!merged && !hasSeam(full, events)) {
        useChatStore.setState({ olderFailed: 'unjoinable' });
        return false;
      }
      useChatStore.setState({ olderFailed: '', olderDone: true });
      if (!merged) return false;
      for (const event of merged.slice(0, merged.length - events.length)) olderIds.add(event.id);
      aplicarEvents(merged, false);
      return false;
    });
  }

  function wirePosition(id: string | undefined): { stem: string; offset: number } | null {
    const at = id?.lastIndexOf(':') ?? -1;
    if (!id || at <= 0 || !/^\d+$/.test(id.slice(at + 1))) return null;
    const offset = Number(id.slice(at + 1));
    return Number.isSafeInteger(offset) ? { stem: id.slice(0, at), offset } : null;
  }

  // Só o começo da conexão abaixo da posição aplicada é reenvio; depois que ela a alcança, posição menor é
  // a mensagem que o servidor segurou até a irmã chegar, e entra.
  function replayedFromOldCursor(ev: ChatEvent, pos: { stem: string; offset: number } | null): boolean {
    if (!pos || !applied || pos.stem !== applied.stem) return false;
    if (pos.offset >= applied.offset) { catchingUp = false; return false; }
    return catchingUp && !idIndex.has(ev.id);
  }

  function noteApplied(pos: { stem: string; offset: number } | null): void {
    if (!pos) return;
    if (applied?.stem !== pos.stem) { applied = { stem: pos.stem, offset: pos.offset }; catchingUp = false; }
    else applied.offset = Math.max(applied.offset, pos.offset);
  }

  // Só depois de o histórico entrar na lista: antes, uma falha no meio pularia o que ele trazia. Sem o cursor
  // (servidor antigo) fica o que já valia, e o SSE pode já estar mais adiante que o retrato.
  function resumeAfter(cursor: string | undefined): void {
    const pos = wirePosition(cursor);
    if (!cursor || !pos || (applied?.stem === pos.stem && pos.offset < applied.offset)) return;
    lastEventId = historyCursor = cursor;
    noteApplied(pos);
  }

  function ingest(ev: ChatEvent): void {
    let { events } = useChatStore.getState();
    let removedQueued = false;
    if (ev.queued_confirmed && ev.id.startsWith('queued-')) {
      retiredQueuedIds.add(ev.id);
      if (!idIndex.has(ev.id)) return;
      events = events.filter((x) => x.id !== ev.id);
      publishEvents(events);
      return;
    }
    if (retiredQueuedIds.has(ev.id)) return;
    // Dedup cruzado fila<->transcript: a fila durável emite user_msg sintético (id
    // "queued-") e o transcript grava depois o user_msg REAL com texto igual — sem
    // isto, toda msg enfileirada (cp-send, composer working) aparece DOBRADA. O backend
    // documenta que o dedup é do front (sse.py: "O front faz o dedup cruzado").
    // Porte do handler de message do Chat.svelte.
    if (ev.kind === 'user_msg' && ev.text) {
      const filas = [...queuedTexts].sort(([a], [b]) => a - b)
        .map(([i, text]) => ({ i, text }));
      if (ev.id.startsWith('queued-')) {
        // Sintético só entra se NENHUMA bolha real já cobre este texto sendo ela dona.
        const candidatos = [...filas.map((f) => f.text), ev.text];
        const coberto = [...realTexts.values()].some(
          (text) => especificidade(text, ev.text!) >= 0 &&
            donoDaLinha(text, candidatos) === candidatos.length - 1,
        );
        if (coberto) return; // real já cobre e é o dono -> ignora o sintético
      } else {
        // Real chegou: remove SÓ a bolha da fila DONA da linha (não todas).
        const dono = donoDaLinha(ev.text, filas.map((f) => f.text));
        if (dono >= 0) {
          const qi = filas[dono].i;
          retiredQueuedIds.add(events[qi].id);
          events = [...events.slice(0, qi), ...events.slice(qi + 1)];
          rebuildIndex(events);
          removedQueued = true;
        }
      }
    }
    // Dedup por id (replay do SSE + seed do history): existente SUBSTITUI (conteúdo
    // pode ter crescido), novo entra no fim.
    const i = idIndex.get(ev.id);
    if (i !== undefined) {
      const previous = events[i];
      if (!removedQueued && sameEvent(ev, previous)) return;
      const next = events.slice();
      next[i] = ev;
      indexText(ev, i);
      publishEvents(next, 'replace');
      return;
    }
    const at = givenUpSlot(events, ev);
    const inside = at < events.length;
    const next = inside ? [...events.slice(0, at), ev, ...events.slice(at)] : [...events, ev];
    if (!inside) {
      idIndex.set(ev.id, next.length - 1);
      indexText(ev, next.length - 1);
    }
    // Reconcilia pending com o evento que acabou de chegar (se for user_msg real)
    const curPending = useChatStore.getState().pending;
    // Só com o painel do servidor: sem ele a bolha `queued-` é a única forma de ver a fila.
    const bound = curPending.length && useChatStore.getState().queuePanel ? bindQueued(curPending, ev) : curPending;
    const nextPending = bound !== curPending ? bound : curPending.length ? reconcilePending(curPending, ev) : curPending;
    const pendingPatch = bound !== curPending || nextPending.length !== curPending.length ? { pending: nextPending } : {};
    if (bound !== curPending) settleEcho(ev.id);
    publishEvents(next, inside ? 'rebuild' : removedQueued ? 'replace' : 'append', pendingPatch);
    if (ev.kind === 'user_msg') confirmSubmission([ev]);
    clearLiveFor(ev);
  }

  // O que um evento novo substitui na tela: o "pensando", a ferramenta em voo e a prévia.
  function clearLiveFor(ev: ChatEvent): void {
    if (ev.kind === 'thinking' && useChatStore.getState().pensamento) limparPensamento();
    if (ev.kind === 'tool_use' && useChatStore.getState().ferramenta) limparFerramenta();
    // Swap prévia->bolha: o bloco real chegou, a prévia sai no MESMO flush.
    if (useChatStore.getState().preview && ((ev.kind === 'assistant_msg' && ev.text) || recordsPreview(ev, useChatStore.getState().preview))) limparPreview();
  }

  // Com a conexão aberta, o que entrou no meio é mais velho que o estado ao vivo na tela: só o que veio depois o substitui.
  function clearLiveAfterShown(events: ChatEvent[], shown: Set<string>): void {
    const last = events.findLastIndex((e) => shown.has(e.id) && !UNANCHORED_ID.test(e.id));
    for (const ev of events.slice(last + 1)) if (!shown.has(ev.id)) clearLiveFor(ev);
  }

  const echoDeadlines = new Map<string, ReturnType<typeof setTimeout>>();
  // O eco de envio com a sessão parada fica na conversa enquanto a mensagem passa pela fila. Se ela continuar na
  // fila quando o painel aparece, o lugar dela é o painel; se a mensagem real não vier, a bolha da fila diz por quê.
  function settleEcho(entry: string): void {
    // Vale também com a tela fechada: o eco que ficasse esconderia a bolha da fila ao reabrir.
    const drop = (onlyListed: boolean) => {
      const { pending, queuePanel } = useChatStore.getState();
      // No prazo final sai também o eco do painel: a bolha da fila, escondida por ele, é quem mostra a falha.
      const echo = pending.find((p) => p.entry === entry && (p.solid || !onlyListed));
      if (!echo || (onlyListed && !queuePanel?.entries.some((e) => `queued-${e.id}` === entry))) return;
      useChatStore.setState({ pending: pending.filter((p) => p !== echo) });
    };
    // Um pouco depois do painel: um instante com a mensagem nos dois lugares, nunca um sem ela.
    setTimeout(() => drop(true), QUEUE_APPEAR_MS + LIVE_FRAME_MS + 60);
    // A entrada listada tarde recomeça o prazo final: o antigo tiraria o eco antes de o painel aparecer.
    clearTimeout(echoDeadlines.get(entry));
    echoDeadlines.set(entry, setTimeout(() => { echoDeadlines.delete(entry); drop(false); }, ECHO_SETTLE_MS));
  }

  // A conversa repete o comando digitado, menos o /clear e o que o Claude Code só anuncia (/compact):
  // o eco que ela não confirmou sai um prazo inteiro depois de a sessão ser vista parada.
  function settleCommandEcho(id: string, stopped = false): void {
    setTimeout(() => {
      const { pending, stateEvent } = useChatStore.getState();
      if (!pending.some((p) => p.id === id)) return;
      // Sem a tela o estado não anda mais: o eco sai em vez de esperar um "parou" que não chega.
      const open = alive && foreground;
      const working = open && stateEvent?.state === 'working';
      if (working || (open && !stopped)) settleCommandEcho(id, !working);
      else useChatStore.setState({ pending: pending.filter((p) => p.id !== id) });
    }, ECHO_SETTLE_MS);
  }

  function connectSSE(): void {
    if (!alive || !foreground) return;
    flushLive();
    const target = destino();
    const base = target?.baseUrl;
    const quadroFalhou = (codigo: string) => {
      if (base !== undefined) registrarDiag({ evento: 'sse.quadro_falhou', nivel: 'erro',
        tela: 'chat', codigo }, base);
    };
    clearTimeout(retryTimer);
    es?.close();
    es = null;
    if (!target) return;
    const attempt = ++sseAttempt;
    catchingUp = holdingReplay = true;
    // Sem a máquina provada a abertura lança, e a reconexão pararia ali até o app voltar do fundo.
    if (baseOf(target) === UNCONFIRMED_BASE) {
      // O fetch pode ignorar o abort: sem prazo, uma decisão presa pararia a reconexão do mesmo jeito.
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<boolean>((resolve) => { timer = setTimeout(() => resolve(true), routeWaitMs(target)); });
      void Promise.race([decidirRota(target).then(() => false), late]).then((timedOut) => {
        clearTimeout(timer);
        if (attempt !== sseAttempt || !alive || !foreground) return;
        if (timedOut) esquecerRota(target.id);
        const current = destino();
        // O histórico falhou pela mesma rota: recarregar tira o erro da tela antes de reabrir o SSE.
        if (current && baseOf(current) !== UNCONFIRMED_BASE) {
          // Esta decisão acabou: se a leitura falhar de novo, é ela que reabre a conexão.
          loadFailures = 0;
          sincronizar();
          return;
        }
        scheduleReconnect(target.baseUrl, 'server_identity_unconfirmed');
      });
      return;
    }

    const lastShown = useChatStore.getState().events.findLast((e) => !UNANCHORED_ID.test(e.id))?.id;
    const unanchored = (!lastEventId || lastEventId === historyCursor) && baseLoaded && lastShown !== undefined;
    // Primeiro quadro já na tela = o reenvio alcançou o histórico. Só vale se nada entrou depois de uma falta anterior.
    let proving = unanchored && (unprovenAfter === null || unprovenAfter === lastShown);
    if (unanchored && unprovenAfter === null) {
      unprovenAfter = lastShown;
      gapRetryDelay = SSE_RETRY_MIN_MS;
    }
    const resumed = baseLoaded && lastEventId !== null;
    let replaying = true;
    let replayed = 0;
    const opened = openingChat({
      provider: identity?.provider ?? undefined,
      surface: identity?.headless === undefined ? undefined : identity.headless ? 'headless' : 'terminal',
      route: routeLabel(target),
      history: useChatStore.getState().events.length,
      cache: openedWarm ? 'warm' : 'cold',
    }, () => openEventStreamForServer(target, name, undefined, lastEventId, unprovenAfter !== null));
    // O adapter pode entregar um quadro já enfileirado depois do close.
    es = {
      addEventListener: (type, listener) => opened.addEventListener(type, event => {
        if (es === source && alive) applyLive(() => listener(event));
      }),
      close: () => opened.close(),
      get readyState() { return opened.readyState; },
      set onerror(listener: EventSourceLike['onerror']) { opened.onerror = listener ? event => { if (es === source && alive) listener(event); } : null; },
      set onopen(listener: EventSourceLike['onopen']) { opened.onopen = listener ? event => { if (es === source && alive) listener(event); } : null; },
    };
    const source = es;
    let queueSeen = false;
    let pluginUiRaw: unknown = null;
    const liveData = new Map<string, string>();

    for (const type of ['plugin_ui', 'plugin_ui_delta']) {
      es.addEventListener(type, (e) => {
        if (es !== source || !alive) return;
        try {
          const data: unknown = JSON.parse(e.data);
          const next = type === 'plugin_ui_delta' ? applyPluginUiDelta(pluginUiRaw, data) : data;
          const pluginUi = parsePluginUi(next);
          pluginUiRaw = next;
          useChatStore.setState({ pluginUi, pluginUiError: null });
        } catch {
          quadroFalhou(type);
          useChatStore.setState({ pluginUiError: m.plugin_ui_falhou() });
          onStreamError(new Error(type));
        }
      });
    }

    // O quadro inteiro e a diferença chegam ao mesmo ouvinte, já como quadro inteiro.
    const onLive = (type: 'preview' | 'pensamento' | 'ferramenta', listener: (e: { data: string }) => void) => {
      source.addEventListener(type, (e) => {
        liveData.set(type, e.data);
        listener(e);
      });
      source.addEventListener(`${type}_delta`, (e) => {
        let data: string;
        try {
          data = applyLiveDelta(liveData.get(type), e.data);
        } catch {
          quadroFalhou(`${type}_delta`);
          onStreamError(new Error(`${type}_delta`));
          return;
        }
        liveData.set(type, data);
        listener({ data });
      });
    };

    // Prova de vida pro watchdog do adapter: SEM listener registrado o wrap do adapter
    // não roda rearmar() e o stream saudável morre aos 25s (mesmo padrão do sessions.ts).
    es.addEventListener('ping', () => {});

    const onFrame = (transcript: boolean) => (e: { data: string; lastEventId?: string }) => {
      // O id ("<stem>:<offset>") é do transcript; quadro sem o seu herda o anterior, e a bolha da fila não conta.
      try {
        const ev = JSON.parse(e.data as string) as ChatEvent;
        // Bolha da fila e nota local não são do transcript: herdam o id do quadro anterior.
        const own = transcript && !ev.id.startsWith('queued-') && !ev.id.startsWith('local-');
        const wire = wirePosition(e.lastEventId);
        const pos = own ? wire : null;
        // A linha do próprio cursor é prova, mesmo que só gere ids que o transcript repete.
        const atCursor = own && historyCursor !== null && e.lastEventId === historyCursor;
        if (proving && transcript && (atCursor || !UNANCHORED_ID.test(ev.id))) {
          proving = false;
          // Provado, o cursor vale como o do SSE: a reconexão não pede a prova de novo.
          if (atCursor || idIndex.has(ev.id)) unprovenAfter = historyCursor = null;
        }
        if (replayedFromOldCursor(ev, pos)) {
          // Um aviso por transcript: o reenvio de cursor velho traz muitos quadros seguidos.
          if (applied && !applied.reported && base !== undefined) {
            applied.reported = true;
            registrarDiag({ evento: 'chat.replay_dropped', nivel: 'aviso', tela: 'chat',
              detalhe: `${pos!.offset} < ${applied.offset}` }, base);
          }
          return;
        }
        if (resumed && replaying && own && !idIndex.has(ev.id) && ++replayed > REPLAY_CAP) {
          if (base !== undefined) registrarDiag({ evento: 'chat.replay_dropped', nivel: 'aviso', tela: 'chat', detalhe: 'replay_too_long' }, base);
          source.close();
          es = null;
          lastEventId = historyCursor = etag = null;
          applied = null;
          // Guardado, o mesmo cursor pediria o reenvio de novo na próxima abertura.
          forgetTail();
          sincronizar(false);
          return;
        }
        // Cursor não recua, nem pelo id herdado: quadro de posição menor já está na tela.
        if (e.lastEventId && !(wire && applied?.stem === wire.stem && wire.offset < applied.offset)) lastEventId = e.lastEventId;
        // Entrada já consumida que a tela não tem: o reenvio a traria de um trecho não carregado, para o fim da conversa.
        // Consumida, a mensagem real vem pelo transcript; a bolha só entra para ligar o eco de um envio daqui.
        if (ev.id.startsWith('queued-') && ev.queued_consumed && !ev.queued_confirmed && !idIndex.has(ev.id)
          && !useChatStore.getState().pending.some((p) => sameMessage(p.text, ev.text ?? ''))) return;
        ingest(ev);
        noteApplied(pos);
      } catch {
        if (e.lastEventId) lastEventId = e.lastEventId;
        quadroFalhou('message');
        // evento ilegível não derruba o stream
      }
    };
    // Reenvio que não alcançou o histórico: a releitura da cauda põe no lugar o que ficou entre os dois.
    const closeGap = () => {
      proving = replaying = false;
      replayEnded();
      if (es !== source || unprovenAfter === null) return;
      void syncTail().then(() => {
        if (es !== source || !alive || !foreground || unprovenAfter === null) return;
        retryTimer = setTimeout(closeGap, gapRetryDelay);
        gapRetryDelay = Math.min(gapRetryDelay * 2, SSE_RETRY_MAX_MS);
      });
    };
    es.addEventListener('caught_up', closeGap);
    es.addEventListener('message', onFrame(true));
    es.addEventListener('queue_confirmed', onFrame(false));
    // Nota que já existia com o total novo: só troca a que está na tela; sem ela, entraria no fim da conversa.
    es.addEventListener('notice_update', (e) => {
      try {
        const ev = JSON.parse(e.data as string) as ChatEvent;
        if (idIndex.has(ev.id)) ingest(ev);
      } catch { quadroFalhou('notice_update'); }
    });

    es.addEventListener('saida', (e) => {
      try {
        useChatStore.setState({ commandOutput: parseCodexOutput(e.data as string) });
      } catch { quadroFalhou('saida'); }
    });

    es.addEventListener('state', (e) => {
      try {
        const ev = JSON.parse(e.data as string) as StateEvent;
        // Turno acabou sem bloco de assistente: ninguém mais viria apagar a prévia — mas pela
        // carência, porque o bloco real ainda pode estar a caminho.
        if (ev.state === 'working') cancelPreviewDrop();
        else {
          dropPreviewSoon();
          // Turno parado ou evento vazio perdido: sem isto o raciocínio/ferramenta ao vivo
          // ficava na tela para sempre, escondendo a linha de trabalho.
          const s = useChatStore.getState();
          if (s.pensamento && pensamentoTimer === undefined) pensamentoTimer = setTimeout(limparPensamento, 3000);
          if (s.ferramenta && ferramentaTimer === undefined) ferramentaTimer = setTimeout(limparFerramenta, 3000);
        }
        const turnSeen = ev.state !== 'working' ? null
          : prevState !== null && prevState !== 'working' ? Date.now()
          : useChatStore.getState().turnSeen;
        // Solidifica pending quando volta a idle (igual ao Chat.svelte): msgs enviadas
        // enquanto working que não viraram entrada gravada viram bolha sólida.
        const curPending = useChatStore.getState().pending;
        const solidPatch =
          prevState !== 'idle' && ev.state === 'idle' && curPending.some((p) => !p.solid)
            ? { pending: curPending.map((p) => ({ ...p, solid: true })) }
            : {};
        if (prevState === 'working' && ev.state !== 'working') saveTailSoon();
        prevState = ev.state;
        // Sessão parada: as páginas que esperavam o transcript saem (script interrompido nunca grava o resultado).
        const waiting = useChatStore.getState().livePages;
        const livePages = waiting.length ? unseenLivePages(waiting, useChatStore.getState().events, ev.state) : waiting;
        useChatStore.setState({
          stateEvent: ev,
          livePages,
          statusLine: ev.status_line ?? null,
          turnSeen,
          ...solidPatch,
        });
      } catch {
        quadroFalhou('state');
        // engolir aqui congela estado/linha de status no valor antigo; stream segue vivo
      }
    });

    onLive('preview', (e) => {
      try {
        const ev = JSON.parse(e.data as string) as PreviewEvent;
        const t = ev.text ?? '';
        const atual = useChatStore.getState().preview;
        // Frame transitório do pane às vezes chega como PREFIXO do texto já mostrado:
        // ignorar, senão o texto recua e re-cresce. Só vale DENTRO da mesma fonte
        // (md/full trocados = fonte nova, passa sempre).
        if (
          t &&
          !!ev.md === previewMd &&
          !!ev.full === previewFull &&
          t.length < atual.length &&
          atual.startsWith(t)
        ) {
          return;
        }
        // VAZIO enquanto working não apaga a bolha (entre ferramentas o extrator manda "");
        // quem apaga de verdade são o assistant_msg real e a saída de working, acima.
        if (!t) {
          if (useChatStore.getState().stateEvent?.state !== 'working') dropPreviewSoon();
          return;
        }
        cancelPreviewDrop();
        previewMd = !!ev.md;
        previewFull = !!ev.full;
        useChatStore.setState({ preview: t, previewMd: !!ev.md });
      } catch {
        quadroFalhou('preview');
        // frame ilegível: mantém o último bom
      }
    });

    onLive('pensamento', (e) => {
      try {
        const t = (JSON.parse(e.data as string) as { text?: string }).text ?? '';
        if (t) {
          clearTimeout(pensamentoTimer);
          pensamentoTimer = undefined;
          useChatStore.setState({ pensamento: t });
        } else if (useChatStore.getState().pensamento && pensamentoTimer === undefined) {
          pensamentoTimer = setTimeout(limparPensamento, 3000);
        }
      } catch {
        quadroFalhou('pensamento');
      }
    });

    onLive('ferramenta', (e) => {
      try {
        const t = (JSON.parse(e.data as string) as { text?: string }).text ?? '';
        if (t) {
          clearTimeout(ferramentaTimer);
          ferramentaTimer = undefined;
          const v = JSON.parse(t) as { nome?: string; input?: Record<string, unknown> };
          useChatStore.setState({ ferramenta: { nome: v.nome ?? 'tool', input: v.input ?? {} } });
        } else if (useChatStore.getState().ferramenta && ferramentaTimer === undefined) {
          ferramentaTimer = setTimeout(limparFerramenta, 3000);
        }
      } catch {
        quadroFalhou('ferramenta');
      }
    });

    // Aviso (`$.ui.toast`) de um mod: o terminal o desenha por alguns segundos e ele não entra no
    // transcript. A reconexão repõe os que ainda não venceram: o id diz quais já passaram por aqui.
    es.addEventListener('plugin_toast', (e) => {
      try {
        const t = parsePluginToast(JSON.parse(e.data as string));
        if (!t || pluginToastsSeen.has(t.id)) return;
        pluginToastsSeen.add(t.id);
        void import('../ui/Toast').then(({ toast }) => toast.mod(t.text, t.plugin, t.timeoutMs));
      } catch {
        quadroFalhou('plugin_toast');
      }
    });

    // Fila do Hangar (Claude e Codex): lista inteira e ordem a cada mudança, de qualquer aparelho.
    es.addEventListener('queue', (e) => {
      queueSeen = true;
      try {
        const data = JSON.parse(e.data as string);
        // Apagadas noutro aparelho: a bolha delas sai daqui também.
        const removed = queueRemovedBubbleIds(data);
        const events = dropQueuedBubbles(useChatStore.getState().events, removed);
        const queuePanel = parseQueuePanel(data);
        const before = useChatStore.getState().queuePanel;
        const pending = settleQueued(useChatStore.getState().pending, queuePanel?.entries ?? [], removed);
        publishEvents(events, 'rebuild', { queuePanel, pending });
        confirmSubmission([]);
        // A entrada pode aparecer no painel depois do prazo contado na chegada da bolha: o eco da conversa sai com ele.
        const listed = (panel: typeof queuePanel, entry: string) => !!panel?.entries.some((e) => `queued-${e.id}` === entry);
        for (const p of pending) {
          if (p.entry && p.solid && listed(queuePanel, p.entry) && !listed(before, p.entry)) settleEcho(p.entry);
        }
      } catch {
        quadroFalhou('queue');
      }
    });

    es.addEventListener('stats', (e) => {
      try {
        useChatStore.setState({ stats: JSON.parse(e.data as string) as StatsEvent });
      } catch {
        quadroFalhou('stats');
        // faixa ilegível: mantém a última boa
      }
    });

    // O retrato (estado, fila, faixa) vem logo depois do reenvio: daí em diante a conexão está em dia. Registrado depois dos
    // ouvintes deles, para o retrato sair no mesmo desenho do reenvio.
    for (const type of ['state', 'queue', 'stats']) es.addEventListener(type, () => { catchingUp = replaying = false; replayEnded(); });

    // O Codex publica a mesma solicitação ao reconectar; só uma nova identidade reabre a folha.
    es.addEventListener('ask_question', (e) => {
      try {
        const payload = JSON.parse(e.data as string) as AskQuestionPayload | null;
        if (!payload) {
          useChatStore.setState({ askPayload: null, askOpen: false, askPiId: null });
          return;
        }
        if (!Array.isArray(payload.questions) || !payload.questions.length) return;
        const current = useChatStore.getState().askPayload;
        if (current && payload.interaction_id === current.interaction_id
            && payload.request_id === current.request_id
            && (payload.interaction_id != null || (payload.provider === 'codex' && current.provider === 'codex'))) {
          // Só a contagem das que esperam mudou: atualiza sem reabrir a folha fechada.
          if (payload.more_after !== current.more_after) useChatStore.setState({ askPayload: payload });
          return;
        }
        useChatStore.setState({ askPayload: payload, askOpen: true, askPiId: null });
      } catch {
        quadroFalhou('ask_question');
        // payload ilegível: o OptionButtons cru segue como saída
      }
    });

    // O replay do hub repete as últimas páginas a cada conexão: entram uma vez, e as que já têm cartão real saem.
    es.addEventListener('page', (e) => {
      const page = parseLivePage(e.data as string);
      if (!page) { quadroFalhou('page'); return; }
      const s = useChatStore.getState();
      const livePages = unseenLivePages(addLivePage(s.livePages, page), s.events, s.stateEvent?.state ?? null);
      if (livePages !== s.livePages) useChatStore.setState({ livePages });
    });

    // Par novo, máscara ou interruptor mudou: quem mostra os prints relê a lista (o evento só traz a hora).
    es.addEventListener('visual', () => reloadVisual(serverId, name));

    es.addEventListener('reset', () => {
      replaying = false;
      convGen++;
      pluginUiRaw = null;
      liveData.clear();
      useChatStore.setState({ pluginUi: null, pluginUiError: null });
      // Transcript trocado (/clear): ids do arquivo antigo não valem mais — zera e recarrega.
      lastEventId = null;
      applied = null;
      etag = null;
      unprovenAfter = null;
      baseLoaded = false;
      replaceOnHistory = false;
      resetAt = Date.now();
      forgetTail();
      retiredQueuedIds.clear();
      dropOlder();
      forgetLoadFailure();
      prevState = null;
      previewMd = false;
      previewFull = false;
      cancelPreviewDrop();
      clearTimeout(pensamentoTimer);
      pensamentoTimer = undefined;
      clearTimeout(ferramentaTimer);
      ferramentaTimer = undefined;
      publishEvents([], 'rebuild', {
        // O /clear não vira user_msg na conversa nova para reconciliar seu eco.
        pending: useChatStore.getState().pending.filter((p) => p.text.trim() !== '/clear'),
        pensamento: '',
        ferramenta: null,
        turnSeen: null,
        stateEvent: null,
        commandOutput: {},
        statusLine: null,
        stats: null,
        preview: '',
        previewMd: false,
        askPayload: null,
        livePages: [],
        askOpen: false,
        askPiId: null,
        askPiDismissed: null,
        queuePanel: null,
        queueEdit: null,
        queueEditExit: null,
        queueBusy: false,
        queueError: null,
        error: '',
        olderFailed: '',
        loading: true,
        opening: NO_OPENING,
      });
      void loadHistory();
    });

    // reset do backoff quando a conexão estabiliza (paridade com Chat.svelte:1017 noteAlive)
    es.onopen = () => {
      if (es !== source) return;
      // Também na reconexão que o próprio EventSource faz sozinho: ela recomeça do cursor.
      flushLive();
      catchingUp = replaying = holdingReplay = true;
      replayed = 0;
      retryDelay = SSE_RETRY_MIN_MS;
      // O evento `visual` perdido com a conexão caída não volta no retrato: a reconexão relê.
      reloadVisual(serverId, name);
      // O retrato chega logo depois de abrir: sem `queue` nele, o painel volta a sair das bolhas.
      clearTimeout(queueAbsentTimer);
      queueAbsentTimer = setTimeout(() => {
        if (es === source && !queueSeen) useChatStore.setState({ queuePanel: null });
      }, QUEUE_SNAPSHOT_MS);
    };
    // Fechar a fonte deixa apenas este backoff dono da repetição, sem polling em paralelo.
    function onStreamError(error: unknown) {
      if (es !== source) return;
      const status = (error as { xhrStatus?: number } | null)?.xhrStatus ?? 0;
      const refused = status >= 400 && status < 500 && status !== 408 && status !== 429;
      es = null;
      source.close();
      if (!alive || !foreground) return;
      clearTimeout(retryTimer);
      if (refused) {
        useChatStore.setState({ sseRecusado: true });
        return;
      }
      scheduleReconnect(base);
    }
    es.onerror = onStreamError;
  }

  function scheduleReconnect(base: string | undefined, codigo?: string): void {
    clearTimeout(retryTimer);
    retryTimer = setTimeout(connectSSE, retryDelay);
    if (base !== undefined) registrarDiag({ evento: 'sse.retentativa', tela: 'chat', espera_ms: retryDelay,
      ...(codigo ? { codigo } : {}) }, base);
    retryDelay = Math.min(retryDelay * 2, SSE_RETRY_MAX_MS);
  }

  // Aviso de falha da fila: some sozinho, como o aviso do PWA, sem ficar sobre uma fila que já mudou.
  function showQueueError(message: string): void {
    clearTimeout(queueErrorTimer);
    useChatStore.setState({ queueError: message });
    queueErrorTimer = setTimeout(() => useChatStore.setState({ queueError: null }), 6000);
  }

  // Descreve só o último envio: some sozinho para não ficar sobre uma conversa que já seguiu.
  function showDeliveryFeedback(feedback: DeliveryFeedback | null): void {
    clearTimeout(deliveryFeedbackTimer);
    useChatStore.setState({ deliveryFeedback: feedback });
    if (feedback) deliveryFeedbackTimer = setTimeout(() => useChatStore.setState({ deliveryFeedback: null }), 12_000);
  }

  // Devolve se a ação foi aceita: a edição só sai quando o servidor gravou o texto novo.
  async function queueAction(run: (target: Server) => Promise<unknown>, onError?: (message: string) => void): Promise<boolean> {
    if (useChatStore.getState().queueBusy) return false;
    const target = destino();
    if (!target) {
      const message = m.chat_servidor_removido();
      onError?.(message);
      showQueueError(message);
      return false;
    }
    clearTimeout(queueErrorTimer);
    useChatStore.setState({ queueBusy: true, queueError: null });
    // A troca de conversa libera a fila: o fim de uma ação de antes não mexe na trava nem no aviso da nova.
    const gen = convGen;
    try {
      await run(target);
      return true;
    } catch (err) {
      if (gen !== convGen) return false;
      const message = formataErro(err) ?? (err instanceof Error ? err.message : String(err));
      onError?.(message);
      showQueueError(message);
      return false;
    } finally {
      if (gen === convGen) useChatStore.setState({ queueBusy: false });
    }
  }

  // Toda saída da edição: o Composer põe `text` no campo, ou o rascunho guardado sem ele. As
  // citações moram dentro do `queueEdit`, então saem junto.
  function dropQueueEdit(text?: string) {
    useChatStore.setState({ queueEdit: null, queueEditExit: text ?? null });
  }

  // Tira da conversa as bolhas da fila dadas pelo id de bolha (`queued-<id>`); devolve a lista nova.
  function dropQueuedBubbles(events: ChatEvent[], ids: Iterable<string>): ChatEvent[] {
    const drop = new Set(ids);
    if (!drop.size) return events;
    for (const id of drop) retiredQueuedIds.add(id);
    return events.filter((e) => !drop.has(e.id));
  }

  const queueEntries = () => {
    const s = useChatStore.getState();
    return currentQueuePanel(s.queuePanel, s.events).entries;
  };

  function resetConversation() {
    convGen++;
    identity = undefined;
    histGen++;
    histAbort?.abort();
    es?.close();
    es = null;
    clearTimeout(retryTimer);
    forgetLoadFailure();
    clearTimeout(queueAbsentTimer);
    clearTimeout(pensamentoTimer);
    pensamentoTimer = undefined;
    clearTimeout(ferramentaTimer);
    ferramentaTimer = undefined;
    cancelPreviewDrop();
    lastEventId = null;
    applied = null;
    etag = null;
    unprovenAfter = null;
    baseLoaded = false;
    replaceOnHistory = false;
    resetAt = Date.now();
    forgetTail();
    retiredQueuedIds.clear();
    dropOlder();
    prevState = null;
    previewMd = false;
    previewFull = false;
    publishEvents([], 'rebuild', { ...useChatStore.getInitialState(), eventsRevision: useChatStore.getState().eventsRevision + 1 });
    sincronizar();
  }

  function rebindConversation() {
    convGen++;
    histGen++;
    sseAttempt++;
    histAbort?.abort();
    es?.close();
    es = null;
    clearTimeout(retryTimer);
    retryDelay = SSE_RETRY_MIN_MS;
    forgetLoadFailure();
    clearTimeout(queueAbsentTimer);
    clearTimeout(pensamentoTimer);
    pensamentoTimer = undefined;
    clearTimeout(ferramentaTimer);
    ferramentaTimer = undefined;
    cancelPreviewDrop();
    lastEventId = null;
    applied = null;
    etag = null;
    unprovenAfter = null;
    baseLoaded = false;
    replaceOnHistory = true;
    resetAt = Date.now();
    forgetTail();
    retiredQueuedIds.clear();
    dropOlder();
    prevState = null;
    previewMd = false;
    previewFull = false;
    useChatStore.setState({
      sseRecusado: false,
      pluginUi: null,
      pluginUiError: null,
      pensamento: '',
      ferramenta: null,
      turnSeen: null,
      stateEvent: null,
      commandOutput: {},
      statusLine: null,
      stats: null,
      preview: '',
      previewMd: false,
      askPayload: null,
      livePages: [],
      askOpen: false,
      askPiId: null,
      askPiDismissed: null,
      queuePanel: null,
      queueEdit: null,
      queueEditExit: null,
      queueBusy: false,
      queueError: null,
      error: '',
      olderFailed: '',
      loading: false,
      opening: NO_OPENING,
    });
    sincronizar();
  }

  const api: ChatApi = {
    use: shownStore,
    flushLive,
    resetConversation,
    setIdentity(next) {
      const change = identity ? conversationChange(identity, next) : null;
      if (change === 'agent') rebindConversation();
      else if (change) resetConversation();
      else if (stored && storedChange(stored, next)) {
        // A lista ao vivo chegou depois do desenho: o que está na tela é de outra conversa.
        forgetTail();
        useChatStore.setState({ opening: NO_OPENING });
        sincronizar();
      } else if (!identity?.jsonl && next.jsonl && baseLoaded && alive && foreground) void loadHistory();
      // Linha sem um campo não apaga o que já se sabia: o próximo valor diferente ainda reinicia a conversa.
      // Só `/clear` voltando para Opening sem arquivo novo ou troca de harness limpa o jsonl anterior.
      identity = { jsonl: change === 'cleared' || change === 'agent' ? (next.jsonl ?? null) : (next.jsonl || identity?.jsonl), tracked: next.tracked ?? identity?.tracked,
        lifecycle_id: next.lifecycle_id || identity?.lifecycle_id, provider: next.provider || identity?.provider,
        headless: next.headless ?? identity?.headless, bench: next.bench ?? identity?.bench };
    },
    // Com um trecho ainda por reler, uma fala antiga igual pode chegar depois do envio e passar por ele.
    historyLoaded: () => baseLoaded && unprovenAfter === null,
    startQueueEdit(id: string, draft: string): string {
      const entry = queueEntries().find((e) => e.id === id);
      if (!entry) return draft;
      const next = beginQueueEdit(entry, draft, useChatStore.getState().queueEdit);
      const split = splitContextRefs(entry.text);
      useChatStore.setState({ queueEdit: { ...next.edit, refs: split?.refs ?? [] }, queueEditExit: null });
      return split ? split.typed : next.composerText;
    },
    cancelQueueEdit() {
      dropQueueEdit();
    },
    dropQueueEdit,
    async submitQueueEdit(text: string): Promise<void> {
      const edit = useChatStore.getState().queueEdit;
      if (!edit || !canUpdateQueueEdit(text, edit.refs)) return;
      // Texto igual ao da fila: só sai da edição, sem pedido.
      const next = queueEditPayload(composeWithContextRefs(citedRefs(edit.refs, text), text), queueEntries().find((e) => e.id === edit.entryId)?.text);
      if (next !== null && !(await queueAction(async (t) => {
        try {
          await editQueuedMessage(name, edit.entryId, next, t);
        } catch (err) {
          // Saiu da fila: a edição fecha já, com o aviso desta recusa; a saída pelo painel não avisa de novo.
          if ((err as { code?: unknown })?.code === 'queue_entry_gone' && useChatStore.getState().queueEdit === edit) {
            dropQueueEdit(queueEditExitText(edit, text));
          }
          throw err;
        }
      }))) return;
      if (useChatStore.getState().queueEdit === edit) dropQueueEdit();
    },
    async removeQueued(id: string) {
      const ok = await queueAction((t) => cancelQueuedMessage(name, id, t));
      if (!ok) return;
      // A bolha da entrada apagada sai junto: sem isto ela voltava à conversa ao deixar o painel.
      publishEvents(dropQueuedBubbles(useChatStore.getState().events, [`queued-${id}`]));
    },
    async discardQueued(id: string) {
      let error: string | null = null;
      const ok = await queueAction((t) => descartarDaFila(name, id, t), (message) => { error = message; });
      if (ok) publishEvents(dropQueuedBubbles(useChatStore.getState().events, [`queued-${id}`]));
      return error;
    },
    // `steered: false` = entrou na frente da fila e a conversa mostra a entrega; só a dica que não
    // apareceu a tempo (a mensagem fica para a próxima pausa) merece aviso.
    async steerQueued(id: string) {
      let hintMissing = false;
      await queueAction(async (t) => {
        hintMissing = (await steerQueuedMessage(name, id, t)).code === 'queue_steer_hint_missing';
      });
      if (hintMissing) showQueueError(m.native_queue_steer_hint_missing());
    },
    async moveQueued(id: string, delta: -1 | 1) {
      const before = moveTarget(queueEntries(), id, delta);
      if (before === undefined) return;
      await queueAction((t) => reorderQueuedMessage(name, id, before, t));
    },
    retain() {
      refs++;
      touchChat(chatKey);
      if (refs === 1 && releaseTimer !== null && !useChatStore.getState().sseRecusado) {
        // A tela voltou antes de a soltura valer: a conexão e a conversa continuam como estavam.
        clearTimeout(releaseTimer);
        releaseTimer = null;
        return;
      }
      if (releaseTimer !== null) { clearTimeout(releaseTimer); teardown(); }
      if (refs === 1) {
        holdDiagUploads();
        alive = true;
        openedWarm = useChatStore.getState().events.length > 0;
        retryDelay = SSE_RETRY_MIN_MS;
        // Recusa da abertura anterior (sessão morta, 404) não vale para a sessão recriada com o mesmo nome.
        useChatStore.setState({ sseRecusado: false });
        startLoadOver();
        sincronizar();
      }
    },
    release() {
      if (refs === 0) return;
      refs--;
      if (refs > 0) return;
      // Remontar a tela solta e retém em seguida: fechar na hora reabriria a conexão e recarregaria a conversa.
      if (releaseGraceMs <= 0) teardown();
      else releaseTimer = setTimeout(teardown, releaseGraceMs);
    },
    loadOlder,
    loadWork,
    loadCall,
    retry: () => {
      const recusado = useChatStore.getState().sseRecusado;
      startLoadOver();
      sincronizar();
      // Recusa definitiva parou o laço de reconexão; tocar em "tentar de novo" é o único caminho
      // de volta, então o retry precisa reabrir o stream, não só recarregar o histórico.
      if (recusado && alive && foreground) {
        useChatStore.setState({ sseRecusado: false });
        retryDelay = SSE_RETRY_MIN_MS;
        connectSSE();
      }
    },
    setForeground(active: boolean) {
      if (active === foreground) return;
      foreground = active;
      if (!active) {
        flushLive();
        if (alive) saveTail(true);
        // Só GET é descartável: POST em voo segue, e transcript, pergunta, pending e cursor ficam.
        histGen++;
        sseAttempt++;
        histAbort?.abort();
        histAbort = null;
        stopOlder(true);
        clearTimeout(retryTimer);
        forgetLoadFailure();
        es?.close();
        es = null;
        return;
      }
      retryDelay = SSE_RETRY_MIN_MS;
      startLoadOver();
      sincronizar();
    },
    openAsk(payload: AskQuestionPayload, piId: string | null = null) {
      useChatStore.setState({ askPayload: payload, askOpen: true, askPiId: piId });
    },
    // Fechar SEM responder: pergunta do Pi/Kimi fica marcada pra não reabrir sozinha (Chat.svelte:728). Ela segue
    // pendente (a pílula reabre): o ID fica para o tool_result que a encerrar tirar a pergunta.
    closeAsk() {
      const { askPiId } = useChatStore.getState();
      useChatStore.setState({ askOpen: false, ...(askPiId ? { askPiDismissed: askPiId } : {}) });
    },
    reopenAsk() {
      if (useChatStore.getState().askPayload) useChatStore.setState({ askOpen: true });
    },
    // Respondida com sucesso: mesma marcação — o tool_result demora ~1s a aterrissar (Chat.svelte:1622-1626).
    markAskDismissed() {
      const { askPiId } = useChatStore.getState();
      useChatStore.setState({ askOpen: false, askPayload: null, ...(askPiId ? { askPiDismissed: askPiId, askPiId: null } : {}) });
    },
    showDeliveryFeedback,
    generation: () => convGen,
    // O user_msg real só chega no fim do turno: sem tirar as "queued-" aqui, o chip seguia aceso
    // sobre uma fila que já foi.
    applySteer(result, expectedGen) {
      if (replaceOnHistory || (expectedGen !== undefined && expectedGen !== convGen)) return;
      const sent = new Set(result.queued_ids ?? []);
      let events = useChatStore.getState().events;
      if (sent.size) events = events.map((e) => (sent.has(e.id) ? { ...e, queued_delivered: true } : e));
      if (result.promoted) events = events.filter((e) => {
        if (e.kind !== 'user_msg' || !e.id.startsWith('queued-')) return true;
        retiredQueuedIds.add(e.id);
        return false;
      });
      publishEvents(events);
    },
    async send(text: string, draftRevision?: number, mode?: QueueSendMode) {
      const trimmed = mode === 'steer' ? text : text.trim();
      if (!trimmed.trim()) return;
      if (!hasAiConsent(useServers.getState().servers.find((s) => s.id === serverId)?.baseUrl)) await requireAiConsent();
      // Destino desta conversa, nunca o servidor ativo: trocar de servidor no meio não desvia o envio.
      const target = useServers.getState().servers.find((s) => s.id === serverId);
      if (!target) throw new Error(m.chat_servidor_removido());
      const wasUnknown = readDraft(serverId, name)?.submission?.status === 'unknown';
      let delivering = false;
      return submitConversationDraft(serverId, name, trimmed, async () => {
        delivering = true;
        confirmedSend = null;
        if (wasUnknown) useChatStore.setState((s) => ({ pending: s.pending.filter((p) => p.text !== trimmed) }));
        showDeliveryFeedback(null);
        const id = `pending-${pendingSeq++}`;
        // Em idle a mensagem é digitada na hora: o eco atenuado parecia mensagem entrando na fila.
        const state = useChatStore.getState().stateEvent?.state;
        const solid = state === 'idle';
        // "Na conversa" fica no fim da conversa, inteiro; trabalhando, o resto que não é Direto espera no painel.
        const conversation = typeof mode === 'object' && mode.kind === 'conversation';
        // Comando de barra só tem linha na fila do servidor no Codex: nos outros o eco fica na conversa.
        const command = isSlashCommand(trimmed) && identity?.provider !== 'codex';
        const queue = state === 'working' && mode !== 'steer' && !conversation && !command && !(typeof mode === 'object' && mode.kind === 'direct');
        // A bolha `queued-` da fila durável sai depois, e o registro real chega com outro id.
        const afterId = useChatStore.getState().events.findLast((e) => e.kind === 'user_msg' && !e.id.startsWith('queued-'))?.id;
        const known = useChatStore.getState().queuePanel?.entries.map((entry) => entry.id) ?? [];
        useChatStore.setState((s) => ({ pending: [...s.pending, { id, text: trimmed, solid, afterId, ...(conversation && { conversation }),
          ...(queue && { queue, known }) }] }));
        try {
          let consumed = false;
          if (mode === 'steer') consumed = (await steerSession(name, trimmed, target))?.consumed === true;
          else if (mode) {
            const sent = await sendWithDelivery(target, name, trimmed, mode);
            // Servidor que não leva "Na conversa" a esta sessão a pôs na fila comum: o eco vai para o painel.
            if (sent === QUEUED_INSTEAD) {
              // O evento da fila pode ter chegado antes da resposta: a entrada já listada leva o eco agora.
              const listed = useChatStore.getState().queuePanel?.entries ?? [];
              useChatStore.setState((s) => ({ pending: settleQueued(s.pending.map((p) => p.id === id ? { ...p, conversation: undefined, queue: true, known } : p), listed, []) }));
            } else if (sent === CONTROL_CONSUMED) consumed = true;
            else showDeliveryFeedback(sent);
          } else if (identity?.provider === 'codex' && isSlashCommand(trimmed)) {
            consumed = (await sendInputReceiptForServer(target, name, trimmed)).consumed;
          } else await sendInputForServer(target, name, trimmed);
          if (consumed) {
            useChatStore.setState((s) => ({ pending: s.pending.filter((p) => p.id !== id) }));
            return;
          }
          // O /clear aceito sai no reset da conversa.
          if (command && trimmed.trim() !== '/clear') settleCommandEcho(id);
        } catch (err) {
          // O /steer também usa 409 quando escreveu sem confirmar: não presumir recusa.
          const steer = mode === 'steer' || (typeof mode === 'object' && mode.kind === 'direct' && !mode.terminalClaude);
          const status = (err as { status?: number } | null)?.status;
          if (steer && status === 409) {
            throw new Error(m.queue_steer_uncertain(), { cause: err });
          }
          // O 503 com código só é recusa no `/input`: o do `/steer` continua incerto.
          if (steer && status === 503) throw Object.assign(new Error((err as Error).message, { cause: err }), { status });
          // A linha local do painel sai em qualquer falha: se a mensagem entrou na fila mesmo assim, o servidor a lista.
          if (queue || isInputRefusal(err)) useChatStore.setState((s) => ({ pending: s.pending.filter((p) => p.id !== id) }));
          else if (command) settleCommandEcho(id);
          throw err;
        }
      }, draftRevision).catch((error: unknown) => {
        // A resposta se perdeu (app em segundo plano), mas a mensagem já está na conversa.
        // Erro de antes do POST (outro envio pendente) nunca vira sucesso.
        if (delivering && (confirmSubmission(useChatStore.getState().events) || confirmedSend === trimmed)) return;
        throw error;
      });
    },
  };
  chatEviction.set(api, {
    canEvict: () => {
      const s = useChatStore.getState();
      return refs === 0 && releaseTimer === null && !s.queueBusy && s.pending.length === 0
        && !s.askOpen && !s.askPayload && !s.queueEdit && !submitting.has(chatKey);
    },
    tailCleared: () => {
      clearTimeout(saveTimer);
      saved = { events: tailEvents(), read: tailRead };
    },
    dispose: () => {
      clearTimeout(saveTimer);
      clearTimeout(previewDropTimer);
      clearTimeout(pensamentoTimer);
      clearTimeout(ferramentaTimer);
      clearTimeout(queueErrorTimer);
      clearTimeout(deliveryFeedbackTimer);
      for (const timer of echoDeadlines.values()) clearTimeout(timer);
      echoDeadlines.clear();
    },
  });
  return api;
}

// Import tardio: o sistema de arquivos só entra quando há cópia a soltar, com ou sem o Composer montado.
function dropLocalCopies(files: readonly { uri?: string }[]): void {
  const uris = files.flatMap(({ uri }) => uri ?? []);
  if (!uris.length) return;
  void import('../chat/draftAttachments').then(({ removeDraftAttachment }) => {
    for (const uri of uris) {
      try { removeDraftAttachment(uri); } catch { /* sobra só um arquivo órfão */ }
    }
  }).catch(() => {});
}

// Envio incerto dado por entregue (pela conversa ou pela pessoa). Falha ao gravar sobe, e o aviso fica.
export function settleDelivered(serverId: string, name: string, draft: ConversationDraft): void {
  const sent = withHeldAudios(draft);
  const next = deliveredDraft(sent);
  if (!next.text && !next.attachments.length && !next.recordings?.length) clearDraft(serverId, name);
  else writeDraft(serverId, name, next);
  dropLocalCopies([...draft.attachments.filter((a) => !next.attachments.some((x) => x.uri === a.uri)),
    ...(sent.recordings ?? []).filter((r) => !next.recordings?.some((x) => x.id === r.id))]);
  chatStore(serverId, name).use.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
}

// O snapshot precede qualquer POST e já esvazia o campo enviado; só a falha devolve o texto.
export async function submitConversationDraft(serverId: string, name: string, text: string, deliver: () => Promise<void>, draftRevision?: number): Promise<void> {
  const key = `${serverId}::${name}`;
  if (submitting.has(key)) throw new Error(m.chat_envio_incerto());
  submitting.add(key);
  const notify = () => chatStore(serverId, name).use.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
  try {
    const stored = readDraft(serverId, name);
    const current: ConversationDraft = stored ? withHeldAudios(stored) : {
      // O Composer descarta rascunho vazio: citação sem texto conserva a revisão enviada,
      // sem devolver ao campo o bloco montado só para o transporte.
      version: 1, text: draftRevision === undefined ? text : '', revision: draftRevision ?? 1,
      transcript: null, attachments: [], submission: null,
    };
    if (current.submission && current.submission.text.trim() !== text.trim()) throw new Error(m.composer_submission_recover_first());
    // O campo pode já ter outra edição (primeiro input, pedido de plano): essa fica onde está.
    const fromField = draftRevision === undefined ? current.text.trim() === text.trim() : current.revision === draftRevision;
    const store = chatStore(serverId, name);
    store.flushLive();
    const live = store.use.getState();
    const same = (t: string | null | undefined) => !!t && sameMessage(text, t);
    // Um envio igual ainda a caminho ecoaria sem horário como se fosse este: aí só o horário confirma.
    // No reenvio do incerto, o igual a caminho é a mesma mensagem, e o eco dele vale.
    const queued = currentQueuePanel(live.queuePanel, live.events).entries;
    const ambiguous = current.submission?.status !== 'unknown' && (live.pending.some((p) => same(p.text))
      || queued.some((q) => same(q.text)));
    const seenIds = [...live.events.filter((e) => e.kind === 'user_msg' && same(e.text)).map((e) => e.id),
      ...queued.filter((q) => same(q.text)).map((q) => `queued-${q.id}`)];
    const sentAudios = [...new Set([...current.recordings ?? [], ...current.dictations ?? []].map((x) => x.id))];
    const submission = { text, draftRevision: draftRevision ?? current.revision, status: 'sending' as const, startedAt: Date.now(), seenIds,
      ...(store.historyLoaded() && !ambiguous ? { untimed: true } : {}),
      ...(fromField ? { typed: current.text, ...(current.spans ? { spans: current.spans } : {}) } : {}),
      ...(fromField && sentAudios.length ? { recordingIds: sentAudios } : {}),
      ...(fromField && current.recordings?.some((r) => r.uri) ? { held: { recordings: current.recordings, dictations: current.dictations } } : {}) };
    // A fila já mostra a mensagem: texto e áudios enviados saem do campo antes da resposta.
    writeDraft(serverId, name, { ...current, submission,
      ...(fromField ? { text: '', revision: current.revision + 1, spans: undefined, dictations: undefined,
        ...(current.recordings ? { recordings: [] } : {}) } : {}) });
    // A resposta das letras saiu com o texto: o destaque some e o que for digitado depois não é tomado por ela.
    const sentPicks = fromField ? forgetLetteredPicks(serverId, name) : undefined;
    notify();
    const settle = (status: 'unknown' | 'rejected' | null) => {
      const arrived = fromField ? takeArrivedAudio(current.dictations) : [];
      const latest = readDraft(serverId, name);
      if (!latest || (current.transcript !== null && latest.transcript !== current.transcript)
        || latest.submission?.draftRevision !== submission.draftRevision || latest.submission.text !== text) return;
      const failed = status !== null && fromField;
      // O texto volta só ao campo que ninguém tocou depois da limpeza; o que a pessoa digitou fica, e o Recuperar traz o outro.
      // Os áudios enviados voltam sempre: o Recuperar só traz o texto.
      const restore = failed && latest.revision === current.revision + 1 && !latest.text.trim();
      if (failed && sentPicks) {
        if (restore) restoreLetteredPicks(serverId, name, sentPicks);
        else parkLetteredPicks(serverId, name, text, sentPicks);
      }
      const sentRecordings = failed ? mergeRecordings(current.recordings, arrived) : [];
      // O ditado inserido saiu com a mensagem: o áudio dele que ainda sobe não entra no rascunho vazio. Com o
      // ditado ainda guardado (limpeza que falhou, áudio só no aparelho), a marca fica: sem ela ele voltaria a "pronto".
      const dictationId = latest.dictationId;
      let dictationSent = status === null && fromField && !!dictationId && dictationId === current.dictationId;
      if (dictationSent) {
        try { dictationSent = readDictation(serverId, name)?.id !== dictationId; } catch { dictationSent = false; }
      }
      const { dictationId: _sent, ...withoutDictation } = latest;
      writeDraft(serverId, name, { ...(dictationSent ? withoutDictation : latest),
        ...(restore ? { text: current.text, spans: current.spans } : {}),
        ...(failed ? { dictations: mergeDictations(current, latest) } : {}),
        ...(restore || sentRecordings.length ? { revision: latest.revision + 1 } : {}),
        ...(sentRecordings.length ? { recordings: [...sentRecordings,
          ...(latest.recordings ?? []).filter((recording) => !sentRecordings.some((sent) => sent.id === recording.id))] } : {}),
        submission: status === null ? null : { ...submission, held: undefined, status },
      });
    };
    try { await deliver(); } catch (error) {
      const rejected = isInputRefusal(error);
      settle(rejected ? 'rejected' : 'unknown');
      if (!rejected && (error instanceof TypeError || isNoResponse(error))) throw new Error(m.chat_envio_incerto(), { cause: error });
      // O porteiro da subida manda só o código; status e código seguem para quem decide pelo erro.
      if (rejected && (error as { code?: unknown } | null)?.code === 'server_starting') {
        throw Object.assign(new Error(m.chat_envio_servidor_subindo(), { cause: error }), { status: 503, code: 'server_starting' });
      }
      throw error;
    }
    // O áudio da nova conversa só existia aqui, e a mensagem com o texto dele chegou.
    if (fromField) dropLocalCopies(current.recordings ?? []);
    // Entregue: falha local aqui não pode virar "não enviado", senão a pessoa reenvia e duplica.
    try { settle(null); } catch (cause) {
      throw new Error(m.nova_conversa_resultado_salvar_erro(), { cause });
    }
  } finally {
    submitting.delete(key);
    notify();
  }
}

// Teto de conversas inativas retidas na RAM (ordem LRU): mantém as últimas conversas quentes e podadas
// para reabertura instantânea; sob aviso real de memória do sistema, reduz para 1.
const MAX_INACTIVE_CHATS = 10;
const MAX_INACTIVE_CHATS_BG = 6;
const MAX_INACTIVE_CHATS_WARNING = 1;
// Menor que a cauda pedida na volta, o que chegou com a conversa fechada refaria a lista inteira na reabertura.
const INACTIVE_EVENT_CAP = TAIL_FIRST;

// Um store por sessão, registry global — remonta só quando todos os consumers soltam.
const chats = new Map<string, ChatApi>();
const chatEviction = new WeakMap<ChatApi, { canEvict: () => boolean; dispose: () => void; tailCleared: () => void }>();
type ChatIdentity = Parameters<ChatApi['setIdentity']>[0];
const chatIdentities = new Map<string, ChatIdentity>();

function touchChat(key: string): void {
  const existing = chats.get(key);
  if (!existing) return;
  chats.delete(key);
  chats.set(key, existing);
}

function evictInactiveChats(excludeKey?: string, limitOverride?: number): void {
  const limit = limitOverride ?? (foregroundAtual ? MAX_INACTIVE_CHATS : MAX_INACTIVE_CHATS_BG);
  const evictable: Array<[string, ChatApi]> = [];
  for (const [key, api] of chats) {
    if (key !== excludeKey && chatEviction.get(api)?.canEvict()) evictable.push([key, api]);
  }
  const excess = evictable.length - limit;
  for (let i = 0; i < excess; i++) {
    const [key, api] = evictable[i];
    chatEviction.get(api)?.dispose();
    chats.delete(key);
  }
}

registerMemoryWarningTrimmer(() => evictInactiveChats(undefined, MAX_INACTIVE_CHATS_WARNING));

export function chatStore(serverId: string, name: string): ChatApi {
  const chave = `${serverId}::${name}`;
  let api = chats.get(chave);
  if (!api) {
    api = criarChatStore(serverId, name);
    const identity = chatIdentities.get(chave);
    if (identity) api.setIdentity(identity);
    chats.set(chave, api);
    evictInactiveChats(chave);
  } else {
    touchChat(chave);
  }
  return api;
}

/** A criação confirmada começa outra vida, mesmo quando reaproveita o nome. */
export function resetCreatedChat(serverId: string, name: string): void {
  const chat = chats.get(`${serverId}::${name}`);
  if (chat) chat.resetConversation();
  else tails?.removeTail(serverId, name);
}

let dropPreopened = () => {};
/** No toque que abre a conversa: a carga começa enquanto a tela entra, e a tela a retém por conta própria. */
export function preopenChat(serverId: string, name: string): void {
  if (!useServers.getState().servers.some((s) => s.id === serverId)) return;
  dropPreopened();
  const chat = chatStore(serverId, name);
  chat.retain();
  const timer = setTimeout(() => dropPreopened(), PREOPEN_MS);
  dropPreopened = () => {
    clearTimeout(timer);
    dropPreopened = () => {};
    chat.release();
  };
}

export function syncChatTranscripts(rows: readonly { serverId: string; name: string; jsonl?: string | null; tracked?: boolean; lifecycle_id?: string | null; provider?: string | null; headless?: boolean; bench_env?: string | null }[]): void {
  for (const row of rows) {
    const key = `${row.serverId}::${row.name}`;
    const identity = { jsonl: row.jsonl ?? null, tracked: row.tracked, lifecycle_id: row.lifecycle_id, provider: row.provider, headless: !!row.headless, bench: !!row.bench_env };
    chatIdentities.set(key, identity);
    chats.get(key)?.setIdentity(identity);
  }
}

export function setChatsForeground(active: boolean): void {
  foregroundAtual = active;
  for (const api of chats.values()) api.setForeground(active);
  if (!active) evictInactiveChats();
}

/** `graceMs`: a espera da soltura nos testes seguintes; zero fecha na hora, como os testes antigos esperam. `opening`: o fim
 *  da conversa pedido antes da cauda; zero não pede. `batch`: junta o que chega ao vivo, como no app. */
export function _resetChatsForTests(graceMs = 0, opening = 0, batch = false): void {
  releaseGraceMs = 0;
  dropPreopened();
  for (const api of chats.values()) api.release();
  chats.clear();
  chatIdentities.clear();
  foregroundAtual = true;
  releaseGraceMs = graceMs;
  openingTail = opening;
  batchLive = batch;
}
