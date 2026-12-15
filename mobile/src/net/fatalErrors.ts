import { prefs } from '../stores/prefs';

type ErrorHandler = (error: unknown, fatal?: boolean) => void;
type Exception = {
  isFatal: boolean;
  name?: string | null;
  message: string;
  originalMessage?: string | null;
  componentStack?: string | null;
  stack?: unknown;
  extraData?: { rawStack?: string };
};
export type FatalErrorMetadata = { platform: string; version?: string; runtime?: string; updateId?: string; embedded?: boolean };
/** A queda do código nativo que o iOS conta pelo MetricKit: números, nomes de classe e `biblioteca+0xdeslocamento`. */
export type NativeCrash = {
  exceptionType?: number;
  exceptionCode?: number;
  signal?: number;
  terminationReason?: string;
  exceptionClass?: string;
  exceptionName?: string;
  appBuild?: string;
  frames: string[];
};
export type FatalErrorReport = {
  timestamp: string;
  name: string;
  message: string;
  route: string;
  stack: string;
  componentStack: string;
  metadata: FatalErrorMetadata;
  /** Ausente no relatório do JS. */
  kind?: 'native';
  /** Na queda nativa, e no fatal do JS quando o iOS mandou o lado nativo da mesma queda. */
  native?: NativeCrash;
};
// `launch`: em que abertura do app o erro do JS foi gravado. `backlog`: quedas tiradas do lugar antes de irem à telemetria.
type StoredError = { report: FatalErrorReport; pending: boolean; noticed?: boolean; launch?: number; backlog?: FatalErrorReport[] };
type Runtime = {
  errorUtils?: { getGlobalHandler(): ErrorHandler; setGlobalHandler(handler: ErrorHandler): void };
  exceptions: { unstable_setExceptionDecorator(decorator: (data: Exception) => Exception): void };
  registerExceptionListener?: (listener: (data: Exception) => void) => void;
  metadata: FatalErrorMetadata;
};
const KEY = 'diagnostics.lastFatalError';
const LAUNCH_KEY = 'diagnostics.launch';
const ROUTE_KEY = 'diagnostics.route';
const BACKLOG_MAX = 5;
let installed = false;
let launch = 0;
let nativeInstalled = false;
let capturing = false;
let route = '/startup';
// A tela da vida anterior e quando aquela vida começou: só a queda de depois desse início aconteceu nela.
let previousLife: { route: string; since: number } | undefined;
const lifeStart = Date.now();
let replaying = false;
let replayAgain = false;
const storedListeners = new Set<() => void>();
// Quem só mostra o relatório: ouve também a confirmação do envio, que não pede outro envio.
const changedListeners = new Set<() => void>();
// O fatal do JS termina em abort, e o iOS manda essa queda numa abertura seguinte, com a hora da entrega e não a da queda:
// a ligação é pela contagem de aberturas, não pelo relógio.
const SAME_CRASH_LAUNCHES = 2;
const SIGNALS: Record<number, string> = { 4: 'SIGILL', 5: 'SIGTRAP', 6: 'SIGABRT', 8: 'SIGFPE', 9: 'SIGKILL', 10: 'SIGBUS', 11: 'SIGSEGV', 13: 'SIGPIPE', 15: 'SIGTERM' };
const EXCEPTIONS: Record<number, string> = { 1: 'EXC_BAD_ACCESS', 2: 'EXC_BAD_INSTRUCTION', 3: 'EXC_ARITHMETIC', 5: 'EXC_SOFTWARE', 6: 'EXC_BREAKPOINT', 10: 'EXC_CRASH', 11: 'EXC_RESOURCE', 12: 'EXC_GUARD' };
// Os valores de `exit` que a telemetria aceita (events.rs, CONTEXT).
const SIGNAL_EXITS: Record<number, string> = { 5: 'sigtrap', 6: 'sigabrt', 9: 'sigkill', 10: 'sigbus', 11: 'sigsegv', 15: 'sigterm' };

// A rota é a do arquivo do Router: nunca leva nome da sessão, servidor ou parâmetros.
// Gravada a cada troca porque a queda nativa só chega na abertura seguinte, quando a rota em memória já é outra.
export function setFatalErrorRoute(segments: readonly string[]): void {
  const next = `/${segments.join('/')}`;
  if (next === route) return;
  route = next;
  saveRoute();
}

function saveRoute(): void {
  try { prefs.set(ROUTE_KEY, JSON.stringify({ route, since: lifeStart })); } catch { /* sem a tela gravada, a queda nativa sai sem rota */ }
}

function safeMessage(value: unknown): string {
  if (typeof value !== 'string') return '[redacted]';
  const line = value.split('\n')[0].replace(/^(?:TypeError|Error|Invariant Violation): /, '');
  if (/^[\w.$]+ is not a function(?:\b|$)/.test(line)) return '[redacted] is not a function';
  // Texto arbitrário de throw/servidor pode ser conversa; só diagnósticos de runtime passam.
  const patterns = [
    /^Cannot read (?:properties|property) of (?:undefined|null)(?: \(reading ['"][^'"]*['"]\))?/,
    /^Cannot read property ['"][^'"]*['"] of (?:undefined|null)/,
    /^(?:undefined|null) is not (?:an object|a function)(?: \(evaluating ['"][^'"]*['"]\))?/,
    /^Property ['"][^'"]*['"] doesn't exist/,
    /^Cannot convert (?:undefined|null)(?: value)? to object/,
    /^Maximum (?:update depth|call stack size) exceeded\.?/,
    /^Out of memory/,
    /^Rendered more hooks than during the previous render\./,
    /^Rendered fewer hooks than expected\./,
    /^Invalid hook call\. Hooks can only be called inside of the body of a function component\./,
    /^Couldn't find (?:the header height|a navigation context|a route object)\./,
    /^Text strings must be rendered within a <Text> component\.?/,
    /^Objects are not valid as a React child/,
    /^Element type is invalid/,
    /^Minified React error #\d+/,
    /^TurboModuleRegistry\.getEnforcing\(\.\.\.\): ['"][^'"]*['"] could not be found/,
  ];
  const diagnostic = patterns.map(pattern => line.match(pattern)?.[0]).find(Boolean);
  return diagnostic?.replace(/(["'`]).*?\1/g, '[redacted]').slice(0, 1500) ?? '[redacted]';
}

function safeFrames(value: unknown): string {
  if (Array.isArray(value)) {
    return value.slice(0, 80).map((frame: Record<string, unknown>) => {
      const name = typeof frame?.methodName === 'string' && /^[\w.$<> -]{1,120}$/.test(frame.methodName) ? frame.methodName : '<anonymous>';
      const base = typeof frame?.file === 'string' ? frame.file.split(/[?#]/)[0].split(/[\\/]/).pop() : '';
      const file = base && /^[\w.-]{1,160}$/.test(base) ? base : 'bundle';
      return `${name}@${file}:${Number(frame?.lineNumber) || 0}:${Number(frame?.column) || 0}`;
    }).join('\n');
  }
  if (typeof value !== 'string') return '';
  return value.split('\n').filter((line) => /^\s*at\s/.test(line) || /^[\w.$<> -]+@/.test(line))
    .slice(0, 80).map((line) => {
      // Linha longa (mensagem embutida na pilha) faria a busca de caminho custar segundos no handler fatal.
      const cleaned = line.slice(0, 1000)
        // Pasta com espaço é real: o OTA do iOS fica em "Library/Application Support".
        .replace(/(?:https?|file):\/\/[^)\n]+/g, (url) => {
          const position = url.match(/:\d+:\d+$/)?.[0] ?? '';
          const file = url.replace(/:\d+:\d+$/, '').split(/[?#]/)[0].split('/').pop() ?? 'bundle';
          return `${file}${position}`;
        })
        .replace(/\/(?:[^():\/\n]+\/)+([^\s():\/]+)/g, '$1');
      return cleaned.match(/^\s*at [\w.$<> -]{1,120} \((?:address at )?[\w.-]+:\d+:\d+\)/)?.[0]
        ?? cleaned.match(/^[\w.$<> -]{1,120}@[\w.-]+:\d+:\d+/)?.[0]
        ?? cleaned.match(/^[\w.$<> -]{1,120}@\d+:\d+/)?.[0]
        ?? cleaned.match(/^\s*at [\w.$<> -]{1,120} \((?:native|<anonymous>)\)/)?.[0]
        ?? '';
    }).filter(Boolean).join('\n').trimEnd().replace(/^\n+/, '').slice(0, 16000);
}

function storeFatal(error: unknown, metadata: FatalErrorMetadata): void {
  if (capturing) return;
  capturing = true;
  try {
    const e = error && typeof error === 'object' ? error as Partial<Exception> : {};
    const name = typeof e.name === 'string' && /^(?:Error|TypeError|ReferenceError|SyntaxError|RangeError|URIError|EvalError|Invariant Violation)$/.test(e.name) ? e.name : Error.name;
    const report: FatalErrorReport = {
      timestamp: new Date().toISOString(), name,
      message: safeMessage(e.originalMessage ?? e.message), route,
      stack: safeFrames(e.extraData?.rawStack ?? e.stack),
      componentStack: safeFrames(e.componentStack), metadata,
    };
    let backlog: FatalErrorReport[] = [];
    try {
      const current = readStored();
      // O handler global repassa o mesmo erro ao ExceptionsManager, que o captura de novo: é a mesma ocorrência.
      const same = !!current && !current.report.kind && current.launch === launch && current.report.name === report.name && current.report.message === report.message
        && current.report.route === report.route && current.report.stack === report.stack && current.report.componentStack === report.componentStack
        && Math.abs(Date.parse(report.timestamp) - Date.parse(current.report.timestamp)) < 60_000;
      // O erro anterior ainda não enviado não some: vai à telemetria antes.
      backlog = current ? (current.pending && !same ? [...(current.backlog ?? []), current.report] : current.backlog ?? []).slice(-BACKLOG_MAX) : [];
    } catch { /* registro ilegível: o erro novo toma o lugar */ }
    // Síncrono: Promise/arquivo assíncrono não termina antes do RCTFatal.
    prefs.set(KEY, JSON.stringify({ report, pending: true, launch, ...(backlog.length ? { backlog } : {}) } satisfies StoredError));
  } catch {
    console.warn('fatal_error_capture_failed');
  } finally { capturing = false; }
}

export function installFatalErrorCapture(runtime: Runtime): void {
  if (installed) return;
  installed = true;
  try {
    launch = (Number(prefs.getString(LAUNCH_KEY)) || 0) + 1;
    prefs.set(LAUNCH_KEY, String(launch));
  } catch { launch = 0; }
  const capture = (error: unknown) => storeFatal(error, runtime.metadata);
  const original = runtime.errorUtils?.getGlobalHandler();
  if (original) runtime.errorUtils?.setGlobalHandler((error, fatal) => {
    if (fatal) capture(error);
    original(error, fatal);
  });
  // React chama ExceptionsManager diretamente; o runtime novo publica pelo ouvinte nativo.
  runtime.exceptions.unstable_setExceptionDecorator((data) => {
    if (data.isFatal) capture(data);
    return data;
  });
  runtime.registerExceptionListener?.((data) => { if (data.isFatal) capture(data); });
}

function readStored(): StoredError | null {
  const raw = prefs.getString(KEY);
  if (!raw) return null;
  const stored = JSON.parse(raw) as StoredError;
  if (!stored?.report || typeof stored.report.message !== 'string' || typeof stored.report.timestamp !== 'string') {
    throw Error('fatal_error_record_invalid');
  }
  return stored;
}

export function readFatalError(): FatalErrorReport | null {
  return readStored()?.report ?? null;
}

/** O relatório e se ele ainda espera o servidor confirmar que o gravou no diário, numa leitura só. */
export function readFatalErrorState(): { report: FatalErrorReport; pending: boolean } | null {
  const stored = readStored();
  return stored ? { report: stored.report, pending: stored.pending === true } : null;
}

// O aviso sai uma vez por erro; o relatório continua em Ajustes > Sobre.
export function takeFatalErrorNotice(): boolean {
  const stored = readStored();
  if (!stored || stored.noticed) return false;
  prefs.set(KEY, JSON.stringify({ ...stored, noticed: true } satisfies StoredError));
  return true;
}

/** Avisa quando uma queda nativa entra depois da abertura (o MetricKit entrega quando quer). */
export function onFatalErrorStored(listener: () => void): () => void {
  storedListeners.add(listener);
  return () => { storedListeners.delete(listener); };
}

export function onFatalErrorChanged(listener: () => void): () => void {
  storedListeners.add(listener);
  changedListeners.add(listener);
  return () => { storedListeners.delete(listener); changedListeners.delete(listener); };
}

export function signalName(signal: number | undefined): string | undefined {
  return signal === undefined ? undefined : SIGNALS[signal];
}

export function exceptionTypeName(type: number | undefined): string | undefined {
  return type === undefined ? undefined : EXCEPTIONS[type];
}

const integer = (value: unknown) => typeof value === 'number' && Number.isSafeInteger(value) ? value : undefined;
const identifier = (value: unknown) => typeof value === 'string' && /^[\w.]{1,80}$/.test(value) ? value : undefined;
const build = (value: unknown) => typeof value === 'string' && /^[\w.+-]{1,32}$/.test(value) ? value : undefined;

/** O resumo do módulo nativo virando o relatório guardado; o formato é conferido de novo aqui. */
export function nativeCrashReport(summary: unknown, metadata: FatalErrorMetadata): FatalErrorReport | null {
  if (!summary || typeof summary !== 'object') return null;
  const s = summary as Record<string, unknown>;
  const at = typeof s.timestamp === 'string' ? Date.parse(s.timestamp) : NaN;
  if (!Number.isFinite(at)) return null;
  const frames = Array.isArray(s.frames) ? s.frames : [];
  const native: NativeCrash = {
    exceptionType: integer(s.exceptionType), exceptionCode: integer(s.exceptionCode), signal: integer(s.signal),
    // Texto do sistema (`Namespace SIGNAL, Code 6`), não da exceção.
    terminationReason: typeof s.terminationReason === 'string' && s.terminationReason ? s.terminationReason.slice(0, 300) : undefined,
    exceptionClass: identifier(s.exceptionClass), exceptionName: identifier(s.exceptionName), appBuild: build(s.appBuild),
    frames: frames.filter((f): f is string => typeof f === 'string' && /^(?:[\w.+-]{1,80}|\?)\+0x[0-9a-f]{1,16}$/.test(f)).slice(0, 40),
  };
  const signal = signalName(native.signal);
  const exception = exceptionTypeName(native.exceptionType);
  return {
    timestamp: new Date(at).toISOString(), name: signal ?? exception ?? 'NativeCrash',
    message: [exception, signal].filter(Boolean).join(' · ') || '[redacted]',
    // De outro binário, a queda pode ser de uma vida anterior à última tela gravada.
    route: s.sameBinary === true && previousLife && at >= previousLife.since ? previousLife.route : '', stack: native.frames.join('\n'), componentStack: '',
    // A atualização pelo ar da vida que caiu não chega no resumo; o runtime atual só vale se o binário é o mesmo.
    metadata: { platform: metadata.platform, version: build(s.appVersion) ?? metadata.version, runtime: s.sameBinary === true ? metadata.runtime : undefined },
    kind: 'native', native,
  };
}

export function storeNativeCrash(summary: unknown, metadata: FatalErrorMetadata): void {
  const report = nativeCrashReport(summary, metadata);
  if (!report?.native) return;
  let current: StoredError | null = null;
  try { current = readStored(); } catch { /* registro ilegível: a queda nova toma o lugar */ }
  const backlog = current?.backlog ?? [];
  // A mesma queda lida de novo (a confirmação ao iOS falhou) não entra outra vez.
  // A tela muda conforme a abertura em que o iOS entrega: a queda é a mesma pelo horário e pelo lado nativo.
  const seen = (r: FatalErrorReport) => r.timestamp === report.timestamp && JSON.stringify(r.native) === JSON.stringify(report.native);
  if (current && (seen(current.report) || JSON.stringify(current.report.native) === JSON.stringify(report.native) || backlog.some(seen))) return;
  if (current) {
    const delta = Date.parse(report.timestamp) - Date.parse(current.report.timestamp);
    // O fatal do JS termina em abort: é a mesma queda, já avisada e contada; só ganha o lado nativo. O nome
    // RCTFatal nem sempre vem; o abort (SIGABRT) da mesma versão, logo nas aberturas seguintes, liga as duas pontas.
    const sameVersion = !current.report.metadata.version || !report.metadata.version || current.report.metadata.version === report.metadata.version;
    const sameCrash = !current.report.kind && !current.report.native && delta >= -60_000 && sameVersion
      && current.launch !== undefined && launch > 0 && launch >= current.launch && launch - current.launch <= SAME_CRASH_LAUNCHES
      && (report.native.signal === 6 || report.native.exceptionName?.startsWith('RCTFatal') === true);
    if (sameCrash) {
      prefs.set(KEY, JSON.stringify({ ...current, report: { ...current.report, native: report.native } } satisfies StoredError));
      for (const listener of storedListeners) listener();
      return;
    }
    // Mais velha que o último erro guardado: o relatório atual fica, e ela só vai à telemetria.
    if (!(delta > 0)) {
      prefs.set(KEY, JSON.stringify({ ...current, backlog: [...backlog, report].slice(-BACKLOG_MAX) } satisfies StoredError));
      for (const listener of storedListeners) listener();
      return;
    }
  }
  // O erro anterior ainda não enviado não some: vai à telemetria antes.
  const kept = current?.pending ? [...backlog, current.report].slice(-BACKLOG_MAX) : backlog;
  prefs.set(KEY, JSON.stringify({ report, pending: true, ...(kept.length ? { backlog: kept } : {}) } satisfies StoredError));
  for (const listener of storedListeners) listener();
}

type NativeCrashModule = { pending(): string | null; consume(json: string): void; addListener(event: 'crash', listener: () => void): unknown };

/** Binário sem o módulo (Android, web, versão anterior do app) passa `null` e nada acontece. */
export function installNativeCrashCapture(native: NativeCrashModule | null | undefined, metadata: FatalErrorMetadata): void {
  if (!native || nativeInstalled) return;
  nativeInstalled = true;
  // Antes da primeira tela desta abertura: o que está gravado ainda é a tela da vida anterior. Esta vida passa a
  // valer já como `/startup`, para a queda antes do primeiro quadro não herdar a tela de outra.
  try {
    const saved = JSON.parse(prefs.getString(ROUTE_KEY) ?? 'null') as { route?: unknown; since?: unknown } | null;
    if (typeof saved?.route === 'string' && typeof saved.since === 'number') previousLife = { route: saved.route, since: saved.since };
  } catch { /* tela ilegível: a queda sai sem rota */ }
  saveRoute();
  const take = () => {
    try {
      const raw = native.pending();
      if (!raw) return;
      let summary: unknown;
      try { summary = JSON.parse(raw); } catch { summary = null; }
      // Ilegível nunca vai passar: sai do iOS para não travar a fila; falha ao gravar fica para a próxima.
      if (!nativeCrashReport(summary, metadata)) {
        native.consume(raw);
        console.warn('native_crash_summary_invalid');
        return;
      }
      storeNativeCrash(summary, metadata);
      native.consume(raw);
    } catch {
      console.warn('native_crash_capture_failed');
    }
  };
  native.addListener('crash', take);
  take();
}

/** A queda para a telemetria: o nome do erro e o modelo da rota, nunca mensagem nem pilha. A nativa vai só com o sinal. */
export function fatalTelemetryEvent(report: FatalErrorReport):
  { evento: 'app.crash'; ts: string; codigo: string; tela: string }
  | { evento: 'app.crash'; nivel: 'erro'; ts: string; codigo: 'native_crash'; exit: string; frames?: string } {
  if (report.kind === 'native') {
    const signal = report.native?.signal;
    const frames = appFrames(report.native?.frames ?? []);
    // Sem o js.fatal ao lado, é esta linha que leva a queda à telemetria do diário, que só lê linha com nível.
    return { evento: 'app.crash', nivel: 'erro', ts: report.timestamp, codigo: 'native_crash',
      exit: signal === undefined ? 'none' : SIGNAL_EXITS[signal] ?? 'signal_other', ...(frames ? { frames } : {}) };
  }
  return { evento: 'app.crash', ts: report.timestamp, codigo: report.name, tela: report.route };
}

// ponytail: bibliotecas da Apple que só lançam e despacham, escritas à mão; outra do sistema ocupa uma das vagas.
const SYSTEM_BINARIES = new Set(['dyld', 'CoreFoundation', 'Foundation', 'UIKitCore', 'GraphicsServices', 'QuartzCore']);
const APP_FRAMES_MAX = 8;
// O campo do diário corta em 300: corte aqui, num quadro inteiro, para nenhum endereço sair pela metade.
const APP_FRAMES_TEXT_MAX = 300;

/** Só endereços: com o mesmo binário, o dSYM diz a função; os quadros do sistema não se simbolizam fora do aparelho. */
function appFrames(frames: readonly string[]): string {
  const app = frames.filter((frame) => {
    const binary = frame.slice(0, frame.lastIndexOf('+'));
    return binary !== '?' && !binary.endsWith('.dylib') && !SYSTEM_BINARIES.has(binary);
  }).slice(0, APP_FRAMES_MAX);
  let text = '';
  for (const frame of app) {
    const next = text ? `${text} ${frame}` : frame;
    if (next.length > APP_FRAMES_TEXT_MAX) break;
    text = next;
  }
  return text;
}

export async function replayFatalError(send: (report: FatalErrorReport) => Promise<boolean>): Promise<void> {
  if (replaying) { replayAgain = true; return; }
  replaying = true;
  try {
    for (const old of readStored()?.backlog ?? []) {
      if (!(await send(old))) return;
      const current = readStored();
      if (current) prefs.set(KEY, JSON.stringify({ ...current, backlog: (current.backlog ?? []).filter((r) => JSON.stringify(r) !== JSON.stringify(old)) } satisfies StoredError));
    }
    const stored = readStored();
    if (!stored?.pending) return;
    if (await send(stored.report)) {
      const current = readStored();
      // O lado nativo que chega durante o envio completa o mesmo erro: não pede outro envio.
      const sent = (report: FatalErrorReport) => JSON.stringify({ ...report, native: report.kind ? report.native : undefined });
      if (current && sent(current.report) === sent(stored.report)) {
        prefs.set(KEY, JSON.stringify({ ...current, pending: false }));
        // A tela do último erro troca o "ainda não enviado" sem precisar reabrir.
        for (const listener of changedListeners) listener();
      }
      // Tirado do lugar durante o envio, ele foi à fila de pendentes; já entregue, sai dela.
      else if (current?.backlog?.length) {
        prefs.set(KEY, JSON.stringify({ ...current, backlog: current.backlog.filter((r) => sent(r) !== sent(stored.report)) } satisfies StoredError));
      }
    }
  } finally {
    replaying = false;
    // Queda guardada durante o envio, mesmo que ele tenha falhado: quem ouve decide de novo (consentimento, espera) e manda.
    if (replayAgain) {
      replayAgain = false;
      for (const listener of storedListeners) listener();
    }
  }
}
