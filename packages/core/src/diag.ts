// Diário de uso — o pedaço que o `apiFetch` precisa, e só ele.
//
// O diário de verdade (fila, envio em lote, captura de erro de JS, plataforma) mora no hospedeiro
// (`mobile/src/net/diag.ts`), porque depende do que só ele tem. Aqui fica apenas a TOMADA: quem tiver um diário se registra, e quem não
// tiver segue sem nenhum — o core nunca pode exigir um.
//
// Mesma regra do outro lado, e ela é a razão do arquivo existir: **nunca entra conteúdo de conversa
// aqui**. Entra o verbo e o desfecho.

export type Nivel = 'ok' | 'aviso' | 'erro';

export interface Evento {
  evento: string;
  /** Fica no diagnóstico local; o cliente pode excluir uma linha da coleta, nunca habilitá-la. */
  local_only?: boolean;
  nivel?: Nivel;
  tela?: string;
  sessao?: string;
  provider?: string;
  codigo?: string;
  detalhe?: string;
  ms?: number;
  /** Início dos intervalos somados em `app.visible_time`; não vira campo do diário. */
  started_at?: string;
  /** Id do pedido HTTP — o MESMO valor aparece na linha que o servidor gravou. */
  req?: string;
  pilha?: string;
  operacao?: string;
  tentativa?: number;
  espera_ms?: number;
  quantidade?: number;
  etapa?: string;
  motivo?: string;
  /** `chat.opened`: sessão com ou sem terminal. */
  surface?: 'terminal' | 'headless';
  /** `chat.opened` e `app.pronto`: o caminho até o servidor, nos nomes de `rota.escolhida`. */
  route?: string;
  /** `chat.opened`: quantos eventos da conversa estavam desenhados ao abrir. */
  history?: number;
  /** `chat.opened`: `warm` quando a conversa guardada no aparelho foi desenhada antes da resposta do servidor. */
  cache?: 'warm' | 'cold';
  /** `lista.returned` e `app.memory`: memória que o sistema cobra do app, em MB. */
  app_mem?: number;
  /** Memória livre do aparelho, em % da total. No iPhone fica de fora: o sistema só diz quanto o app ainda pode usar. */
  mem_free?: number;
  /** Minutos desde que o app abriu. */
  uptime_min?: number;
  /** Conversas fechadas desde que o app abriu. */
  chats_closed?: number;
  /** `lista.returned`: o maior intervalo entre dois quadros da thread de UI na volta, em ms. */
  freeze_ms?: number;
  /** `app.pronto`: servidores cadastrados no aparelho. */
  servers?: number;
  /** Retrato das preferências (`POST /api/telemetry`): preferência → valor de lista; o diário não guarda. */
  values?: Record<string, string>;
  /** Id do aparelho para o servidor contar um retrato por dia; fica fora do diário. */
  device?: string;
  /** Versão do app (números com ponto) e, no Expo, o `native-N` do binário. */
  versao?: string;
  runtime?: string;
  /** Classe do erro pela `errorClass`; o texto do erro não sai do aparelho. */
  classe?: string;
  /** Falha de rede: a máquina aberta no app (`self`) ou outra cadastrada (`peer`). */
  alvo?: 'self' | 'peer';
}

export interface DiagSink {
  registrar(ev: Evento, destino?: string): void;
  /** Id curto do pedido. Vem do hospedeiro pra os ids não divergirem entre os dois lados. */
  novoReq(): string;
}

let _sink: DiagSink | null = null;
export function configureDiag(sink: DiagSink): void { _sink = sink; }

/** Sem diário registrado, some — o core não depende de haver um. */
export function registrar(ev: Evento, destino?: string): void {
  try { _sink?.registrar(ev, destino); } catch { /* Diário não interrompe a operação. */ }
}

const HTTP_CLASSES = new Set([400, 401, 403, 404, 405, 408, 409, 410, 413, 422, 429, 500, 501, 502, 503, 504]);

/** A classe do erro numa lista fechada (`ERROR_CLASSES` do servidor), lida aqui do tipo, do status e do código; a
 *  mensagem só é olhada no aparelho e nunca vai ao diário pela classe. `undefined` quando nada diz. */
export function errorClass(error: unknown): string | undefined {
  if (!error || typeof error !== 'object') return undefined;
  const { name, message, status, code } = error as { name?: unknown; message?: unknown; status?: unknown; code?: unknown };
  if (code === 'server_starting') return 'server_starting';
  if (code === 'server_identity_unconfirmed') return 'route_unproven';
  if (name === 'AbortError') return 'cancelled';
  if (name === 'TimeoutError') return 'timeout';
  if (name === 'SyntaxError') return 'json_invalid';
  const text = typeof message === 'string' ? message : '';
  const http = typeof status === 'number' ? status : Number(/^(\d{3}):/.exec(text)?.[1]);
  if (HTTP_CLASSES.has(http)) return `http_${http}`;
  if (/\b(TLS|SSL|certificate|CERT_)/i.test(text)) return 'tls';
  if (name === 'TypeError' && /network request failed|failed to fetch|load failed|networkerror/i.test(text)) return 'unreachable';
  return undefined;
}

/** Sem diário registrado, devolve '' — o cabeçalho `X-Hangar-Req` sai vazio e nada quebra. */
export function novoReq(): string {
  try { return _sink?.novoReq() ?? ''; } catch { return ''; }
}

/** Uma falha recente contra um servidor, no formato que o relatório de diagnóstico leva. */
export interface RecentFailure {
  /** Segundos desde a época. */
  ts: number;
  /** `METHOD /rota` com os segmentos variáveis trocados por `*`. */
  route: string;
  /** 0 = sem resposta (rede, prazo). */
  status: number;
  code: string | null;
}

const FAILURES_PER_SERVER = 50;
const FAILURE_CODE = /^[a-z0-9_.:-]{1,64}$/;
// Só em memória: o relatório leva o que esta aba viu, sem gravar nada no aparelho.
const _failures = new Map<string, RecentFailure[]>();

export function recordFailure(serverKey: string, failure: RecentFailure): void {
  const code = failure.code && FAILURE_CODE.test(failure.code) ? failure.code : null;
  const list = _failures.get(serverKey) ?? [];
  list.unshift({ ...failure, code });
  if (list.length > FAILURES_PER_SERVER) list.length = FAILURES_PER_SERVER;
  _failures.set(serverKey, list);
}

/** Mais recentes primeiro, até 50. Várias chaves: o mesmo servidor alcançado por mais de um endereço. */
export function recentFailures(...serverKeys: string[]): RecentFailure[] {
  const keys = [...new Set(serverKeys.filter(Boolean))];
  return keys.flatMap((k) => _failures.get(k) ?? [])
    .sort((a, b) => b.ts - a.ts)
    .slice(0, FAILURES_PER_SERVER);
}

// só para testes — permite isolar o "sem configurar"
export function _resetDiagForTests(): void { _sink = null; _failures.clear(); }
