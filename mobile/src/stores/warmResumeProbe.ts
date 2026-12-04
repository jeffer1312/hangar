/**
 * Corrida especulativa para sondas HTTP na volta do segundo plano (warm resume).
 * Se o socket HTTP/1.1 keep-alive reaproveitado ficou meio aberto (blackholed), uma segunda sonda
 * com `Connection: close` entra em paralelo após `staggerMs` (ou na hora se a primeira cair), sem
 * derrubar links celulares lentos que ainda respondam pela primeira tentativa.
 */
export const WARM_RESUME_STAGGER_MS = 600;

const FRESH_SOCKET_HEADERS: Record<string, string> = {
  Connection: 'close',
  'Cache-Control': 'no-cache',
};

export interface WarmProbeAttempt {
  freshSocket: boolean;
  signal: AbortSignal;
  headers?: Record<string, string>;
}

export interface WarmProbeOptions<T> {
  run: (attempt: WarmProbeAttempt) => Promise<T>;
  signal: AbortSignal;
  staggerMs?: number;
}

function makeAbortError(reason: unknown): Error {
  if (reason instanceof Error) return reason;
  if (typeof DOMException === 'function' && reason instanceof DOMException) return reason;
  if (typeof DOMException === 'function') return new DOMException('The operation was aborted.', 'AbortError');
  return Object.assign(new Error('The operation was aborted.'), { name: 'AbortError' });
}

export function raceWarmProbe<T>(options: WarmProbeOptions<T>): Promise<T> {
  const { run, signal, staggerMs = WARM_RESUME_STAGGER_MS } = options;

  return new Promise<T>((resolve, reject) => {
    const firstCtrl = new AbortController();
    const secondCtrl = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let settled = false;
    let firstFailed = false;
    let secondStarted = false;
    let secondFailed = false;

    const cleanup = () => {
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      signal.removeEventListener('abort', onOuterAbort);
    };

    const finishOk = (value: T, loser: AbortController) => {
      if (settled) return;
      settled = true;
      cleanup();
      loser.abort();
      resolve(value);
    };

    const finishErr = (error: unknown) => {
      if (settled) return;
      settled = true;
      cleanup();
      firstCtrl.abort(signal.aborted ? signal.reason : undefined);
      secondCtrl.abort(signal.aborted ? signal.reason : undefined);
      reject(error);
    };

    const onOuterAbort = () => {
      // Rejeita de imediato mesmo que o transporte subjacente ignore ou atrase o aborto do sinal.
      finishErr(makeAbortError(signal.reason));
    };

    const startSecond = () => {
      if (settled || secondStarted || signal.aborted) return;
      secondStarted = true;
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      let p: Promise<T>;
      try {
        p = run({ freshSocket: true, signal: secondCtrl.signal, headers: { ...FRESH_SOCKET_HEADERS } });
      } catch (error) {
        p = Promise.reject(error);
      }
      p.then(
        (value) => finishOk(value, firstCtrl),
        (error) => {
          secondFailed = true;
          if (firstFailed || signal.aborted) finishErr(error);
        },
      );
    };

    if (signal.aborted) {
      firstCtrl.abort(signal.reason);
      secondCtrl.abort(signal.reason);
      reject(makeAbortError(signal.reason));
      return;
    }

    signal.addEventListener('abort', onOuterAbort, { once: true });
    timer = setTimeout(startSecond, staggerMs);

    let firstPromise: Promise<T>;
    try {
      firstPromise = run({ freshSocket: false, signal: firstCtrl.signal });
    } catch (error) {
      firstPromise = Promise.reject(error);
    }
    firstPromise.then(
      (value) => finishOk(value, secondCtrl),
      (error) => {
        firstFailed = true;
        if (signal.aborted || secondFailed) {
          finishErr(error);
          return;
        }
        startSecond();
      },
    );
  });
}
