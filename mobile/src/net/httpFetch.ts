import { Platform } from 'react-native';

/**
 * Roteia requisições `http://` e `https://` pelo `expo/fetch` com `credentials: 'omit'` por padrão
 * para evitar o `WebView CookieManager` no Android (o Hangar autentica por Bearer token).
 * URIs locais (`file://`, `content://`, `data:`) seguem no `fetch` original do React Native.
 */
export interface HttpFetchOptions {
  baseFetch: typeof fetch;
  expoFetch?: typeof fetch | null;
  platform?: string;
  warm?: boolean;
}

const WARMUP_URL = 'https://warmup.invalid';

let freshSeq = 0;

// O `expo/fetch` ignora `cache`: no iOS só um endereço que nunca se repete deixa o cache de fora. O Android revalida sozinho.
function bypassCache(url: string): string {
  return `${url}${url.includes('?') ? '&' : '?'}_=${Date.now().toString(36)}-${++freshSeq}`;
}

let installed = false;
let warmed = false;

function urlOf(input: RequestInfo | URL): string {
  if (typeof input === 'string') return input;
  if (input instanceof URL) return input.href;
  return input.url;
}

function isHttpUrl(url: string): boolean {
  return url.startsWith('http://') || url.startsWith('https://');
}

function signalOf(input: RequestInfo | URL, init?: RequestInit): AbortSignal | null | undefined {
  if (init?.signal !== undefined) return init.signal;
  if (typeof input === 'object' && input !== null && !(input instanceof URL) && 'signal' in input) {
    return input.signal;
  }
  return undefined;
}

function makeAbortError(): Error {
  if (typeof DOMException === 'function') {
    return new DOMException('aborted', 'AbortError');
  }
  return Object.assign(new Error('aborted'), { name: 'AbortError' });
}

function normalizeAbortError(signal: AbortSignal | null | undefined, error: unknown): unknown {
  if (!signal?.aborted) return error;
  const reason: unknown = signal.reason;
  if (reason instanceof Error) return reason;
  if (typeof DOMException === 'function' && reason instanceof DOMException) return reason;
  return makeAbortError();
}

function resolveExpoFetch(platform: string): typeof fetch | null {
  if (platform !== 'android' && platform !== 'ios') return null;
  try {
    // Carregamento sob demanda para manter os testes Node/Vitest sem o módulo nativo do Expo.
    const mod = require('expo/fetch') as { fetch?: typeof fetch };
    return typeof mod.fetch === 'function' ? mod.fetch : null;
  } catch {
    return null;
  }
}

export function createHttpFetch(options: HttpFetchOptions): typeof fetch {
  const { baseFetch, expoFetch } = options;
  if (!expoFetch) return baseFetch;
  return ((input: RequestInfo | URL, init?: RequestInit) => {
    const url = urlOf(input);
    if (!isHttpUrl(url)) return baseFetch(input, init);
    const nextInit: RequestInit = init?.credentials !== undefined
      ? init
      : { ...init, credentials: 'omit' };
    const signal = signalOf(input, nextInit);
    // O `expo/fetch` rejeita aborto e timeout com `FetchError` (`name: 'Error'`), quebrando
    // `isAbortError`/`isTimeoutError` e marcando queda de rede no esfriamento. Normalizamos aqui.
    const bypass = options.platform === 'ios' && nextInit.cache === 'no-store' && (nextInit.method ?? 'GET') === 'GET';
    const target = bypass && typeof input === 'string' ? bypassCache(input) : input;
    return expoFetch(target, nextInit).catch((error) => {
      throw normalizeAbortError(signal, error);
    });
  }) as typeof fetch;
}

/**
 * Pré-aquece `OkHttp` + `WebView CookieManager` no Android durante a avaliação do bundle via domínio
 * reservado RFC 2606 (`.invalid`), para que o primeiro stream XHR (`react-native-sse`) não pague a
 * inicialização fria de forma síncrona.
 */
export function warmAndroidNetwork(options: { baseFetch: typeof fetch; platform: string }): void {
  if (warmed || options.platform !== 'android') return;
  warmed = true;
  try {
    void Promise.resolve(options.baseFetch(WARMUP_URL, { method: 'HEAD' })).catch(() => {});
  } catch {
    // Falha esperada: domínio `.invalid` nunca resolve.
  }
}

export function installHttpFetch(options?: Partial<HttpFetchOptions>): void {
  if (installed) return;
  installed = true;
  const platform = options?.platform ?? Platform.OS;
  const baseFetch = options?.baseFetch ?? globalThis.fetch.bind(globalThis);
  const expoFetch = options && 'expoFetch' in options ? options.expoFetch : resolveExpoFetch(platform);
  if (options?.warm !== false) warmAndroidNetwork({ baseFetch, platform });
  globalThis.fetch = createHttpFetch({ baseFetch, expoFetch, platform });
}

export function _resetHttpFetchForTests(): void {
  installed = false;
  warmed = false;
}
