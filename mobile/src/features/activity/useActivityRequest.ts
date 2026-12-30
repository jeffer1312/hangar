import { useCallback, useEffect, useRef } from 'react';
import { AppState } from 'react-native';
import * as m from '@hangar/core/src/paraglide/messages';
import { createForegroundReturnTracker } from '../../net/foregroundTracker';

const LIMIT_MS = 15_000;
const RETURNED = Symbol('returned');

export class ActivityTimeout extends Error {
  constructor() {
    super(m.chat_historico_sem_resposta());
  }
}

/** O prazo só vale com o app aberto: a leitura cortada pelo segundo plano sai de novo na volta, sem virar erro. */
export function useActivityRequest() {
  const cleanups = useRef(new Set<() => void>());
  useEffect(() => () => {
    for (const cleanup of cleanups.current) cleanup();
    cleanups.current.clear();
  }, []);

  // A API compartilhada não aceita AbortSignal nestas leituras; a folha limita a própria espera.
  return useCallback(async <T,>(request: () => Promise<T>): Promise<T> => {
    for (;;) {
      const tracker = createForegroundReturnTracker(AppState.currentState);
      let timer: ReturnType<typeof setTimeout> | undefined;
      let comeBack: (value: typeof RETURNED) => void;
      const returned = new Promise<typeof RETURNED>((resolve) => { comeBack = resolve; });
      const watch = AppState.addEventListener('change', (state) => {
        if (tracker.onChange(state).returnedFromBackground) comeBack(RETURNED);
      });
      const timeout = new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new ActivityTimeout()), LIMIT_MS);
      });
      const cleanup = () => { clearTimeout(timer); watch.remove(); };
      cleanups.current.add(cleanup);
      try {
        const result = await Promise.race([request(), timeout, returned]);
        if (result !== RETURNED) return result as T;
      } catch (error) {
        if (tracker.isForeground()) throw error;
        await returned;
      } finally {
        cleanup();
        cleanups.current.delete(cleanup);
      }
    }
  }, []);
}
