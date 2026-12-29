import EventSource from 'react-native-sse';
import type { EventSourceLike } from '@hangar/core';
import { registrarDiag, novoReqDiag, rotaGenerica } from '@hangar/core';
import { takeChatOpenFields } from './chatOpen';

const quedas = new Map<string, { inicio: number; tentativa: number }>();

// Status que não muda de resposta por insistir: token inválido, sem permissão, sessão que não
// existe, método/rota errados. 408 e 429 ficam de fora porque pedem exatamente o contrário —
// tentar de novo mais tarde —, e 5xx também: backend reiniciando volta sozinho.
function recusaDefinitiva(status: number): boolean {
  return status >= 400 && status < 500 && status !== 408 && status !== 429;
}

// react-native-sse roda sobre XMLHttpRequest: o cliente acumula todo o texto recebido em
// `_response` (JS) e `RCTNetworkTask._data` (iOS) enquanto o stream fica aberto. Girar a
// conexão por volume recebido devolve esse buffer sem derrubar os ouvintes nem perder o cursor.
const ROTATE_CHARS = 1_500_000;
const ROTATE_MIN_MS = 30_000;

export function createEventSource(
  url: string,
  opts: { withCredentials: boolean; headers?: Record<string, string> },
): EventSourceLike {
  const inicio = Date.now();
  const chatFields = takeChatOpenFields();
  let req = '';
  let destino = '';
  let chave = '';
  let rota = '';
  try {
    const endereco = new URL(url);
    const headerReq = Object.entries(opts.headers ?? {}).find(([key]) => key.toLowerCase() === 'x-hangar-req')?.[1];
    req = headerReq || endereco.searchParams.get('diag_req') || novoReqDiag();
    if (req) {
      endereco.searchParams.set('diag_req', req);
      url = endereco.toString();
    }
    const api = endereco.pathname.indexOf('/api/');
    if (api >= 0) {
      destino = endereco.origin + endereco.pathname.slice(0, api);
      chave = destino + endereco.pathname.slice(api);
      rota = rotaGenerica(endereco.pathname.slice(api));
    }
  } catch { /* URL inválida será tratada pelo transporte; nunca usar o servidor ativo como destino. */ }
  const anterior = quedas.get(chave);
  const tentativa = (anterior?.tentativa ?? 0) + 1;
  if (anterior) anterior.tentativa = tentativa;
  const anotar = (evento: string, codigo?: string, ms?: number) => {
    if (destino) registrarDiag({ evento, req, tentativa, codigo, ms, detalhe: rota,
      nivel: evento === 'sse.caiu' ? 'aviso' : 'ok' }, destino);
  };
  const falhou = (codigo: string) => {
    if (chave && !quedas.has(chave)) {
      // ponytail: até 200 conexões interrompidas em memória; histórico durável pertence ao diário.
      if (quedas.size >= 200) quedas.delete(quedas.keys().next().value!);
      quedas.set(chave, { inicio: Date.now(), tentativa });
    }
    anotar('sse.caiu', codigo, Date.now() - inicio);
  };
  let primeiroQuadro = true;
  const chegou = () => {
    const queda = quedas.get(chave);
    if (!primeiroQuadro && !queda) return;
    primeiroQuadro = false;
    const took = Date.now() - (queda?.inicio ?? inicio);
    anotar(queda ? 'sse.voltou' : 'sse.conectou', undefined, took);
    // Conversa aberta: o primeiro quadro da conversa; a lista (`/api/sessions/events`) fica de fora.
    if (!queda && destino && rota === '/api/sessions/*/events') registrarDiag({ ...chatFields, evento: 'chat.opened', req, ms: took }, destino);
    quedas.delete(chave);
  };
  anotar(anterior ? 'sse.reconectando' : 'sse.abrir');
  // react-native-sse 1.2.1 não expõe readyState/status público (verificado no index.d.ts); rastreamos via eventos.
  let estado = 0; // 0 CONNECTING, 1 OPEN, 2 CLOSED
  let vigia: ReturnType<typeof setTimeout> | null = null;
  const errHandlers = new Set<(ev: unknown) => void>();
  let curOnError: ((ev: unknown) => void) | null = null;
  let curOnOpen: ((ev: unknown) => void) | null = null;
  const userListeners = new Map<string, Array<(ev: unknown) => void>>();
  let openedAt = inicio;
  let receivedChars = 0;
  let lastEventId: string | null = null;
  let hadReset = false;

  const closeNative = (instance: EventSource) => {
    // A lib agenda _pollAgain DEPOIS de despachar 'error' (EventSource.js:121-134); um close
    // síncrono de dentro do handler só limpa o timer anterior. Este mata o que nasce em seguida.
    instance.removeAllEventListeners();
    instance.close();
    setTimeout(() => instance.close(), 0);
  };

  let es!: EventSource;
  const fechar = () => {
    if (estado === 2) return;
    if (vigia) clearTimeout(vigia);
    vigia = null;
    estado = 2;
    closeNative(es);
  };
  const rearmar = () => {
    if (vigia) clearTimeout(vigia);
    vigia = setTimeout(() => {
      falhou('silencio');
      fechar();
      errHandlers.forEach((f) => f({ type: 'timeout' }));
    }, 25_000);
  };

  const rotationHeaders = (): Record<string, string> | undefined => {
    // Preserva a referência original sem cursor; com cursor ou após reset, limpa qualquer caixa de Last-Event-ID.
    if (!lastEventId && !hadReset) return opts.headers;
    const next: Record<string, string> = {};
    for (const [k, v] of Object.entries(opts.headers ?? {})) {
      if (k.toLowerCase() !== 'last-event-id') next[k] = v;
    }
    if (lastEventId) next['Last-Event-ID'] = lastEventId;
    return next;
  };

  const openNative = (headers: Record<string, string> | undefined): EventSource =>
    // A lib trata `timeout` como TETO da conexão (error+close aos Ns mesmo com stream saudável —
    // EventSource.js:157-163). Watchdog de inatividade é nosso: qualquer evento rearma; 25s de
    // silêncio (ping do backend é 10s) = fecha e avisa os handlers de error do consumidor.
    // O padrão da lib atrasa toda conexão. Zero ainda abre depois deste tick, com os ouvintes já registrados.
    new EventSource(url, { headers, pollingInterval: 3_000, timeoutBeforeConnection: 0 });

  const rotate = () => {
    if (estado === 2) return;
    const previous = es;
    receivedChars = 0;
    openedAt = Date.now();
    let next: EventSource | null = null;
    try {
      next = openNative(rotationHeaders());
      es = attachNative(next);
      closeNative(previous);
      rearmar();
    } catch (e) {
      if (next && next !== es) closeNative(next);
      falhou('abertura');
      fechar();
      errHandlers.forEach((fn) => fn({ type: 'exception', error: e }));
    }
  };

  const trackAndMaybeRotate = (type: string, ev: unknown) => {
    if (estado === 2) return;
    if (type === 'reset') {
      lastEventId = null;
      hadReset = true;
    }
    if (ev && typeof ev === 'object') {
      const frame = ev as { data?: unknown; lastEventId?: unknown };
      if (typeof frame.lastEventId === 'string') lastEventId = frame.lastEventId || null;
      if (typeof frame.data === 'string') receivedChars += frame.data.length;
    }
    if (receivedChars >= ROTATE_CHARS && Date.now() - openedAt >= ROTATE_MIN_MS) rotate();
  };

  const isDataType = (type: string) =>
    type === 'message' || type === 'state' || type === 'preview' || type === 'reset' ||
    type === 'ping' || type === 'ask_question' || type === 'stats' ||
    type === 'pensamento' || type === 'ferramenta' || type === 'plugin_toast' ||
    type === 'plugin_ui' || type === 'plugin_ui_delta' ||
    type === 'preview_delta' || type === 'pensamento_delta' || type === 'ferramenta_delta';

  const bindType = (instance: EventSource, type: string) => {
    const isLifecycle = type === 'error' || type === 'close' || type === 'open';
    const normalize = isDataType(type);
    instance.addEventListener(type as never, ((ev: unknown) => {
      if (instance !== es || estado === 2) return;
      if (!isLifecycle) {
        chegou();
        rearmar();
      }
      const payload = normalize
        ? { data: (ev as { data: string }).data, lastEventId: (ev as { lastEventId?: string | null }).lastEventId ?? undefined }
        : ev;
      const list = userListeners.get(type);
      if (list) {
        for (const fn of [...list]) {
          if (instance !== es || estado === 2) return;
          fn(payload);
        }
      }
      if (!isLifecycle && instance === es && estado !== 2) trackAndMaybeRotate(type, ev);
    }) as never);
  };

  const attachNative = (instance: EventSource): EventSource => {
    instance.addEventListener('open', (ev: unknown) => {
      if (instance !== es || estado === 2) return;
      estado = 1;
      rearmar();
      curOnOpen?.(ev);
    });
    // Recusa definitiva interrompe o polling; erro temporário deixa o consumidor decidir o retry.
    instance.addEventListener('error', (ev: unknown) => {
      if (instance !== es || estado === 2) return;
      const status = (ev as { xhrStatus?: number } | null)?.xhrStatus ?? 0;
      falhou(Number.isInteger(status) && status >= 100 && status <= 599 ? String(status) : 'rede');
      if (recusaDefinitiva(status)) fechar();
      errHandlers.forEach((fn) => fn(ev));
    });
    instance.addEventListener('close', () => {
      if (instance !== es || estado === 2) return;
      falhou('servidor_fechou');
      fechar();
      errHandlers.forEach((fn) => fn({ type: 'close' }));
    });
    for (const type of userListeners.keys()) bindType(instance, type);
    return instance;
  };

  try {
    es = attachNative(openNative(opts.headers));
  } catch (e) {
    falhou('abertura');
    throw e;
  }

  return {
    addEventListener(type, fn) {
      let list = userListeners.get(type);
      if (!list) {
        list = [];
        userListeners.set(type, list);
        bindType(es, type);
      }
      list.push(fn as (ev: unknown) => void);
    },
    close() {
      fechar();
    },
    get readyState() {
      return estado;
    },
    // emenda 4: atribuição substitui, não acumula
    set onerror(fn) {
      if (curOnError) errHandlers.delete(curOnError);
      curOnError = fn as ((ev: unknown) => void) | null;
      if (fn) errHandlers.add(fn as (ev: unknown) => void);
    },
    get onerror() {
      return null;
    },
    set onopen(fn) {
      curOnOpen = fn as ((ev: unknown) => void) | null;
    },
    get onopen() {
      return null;
    },
  };
}
