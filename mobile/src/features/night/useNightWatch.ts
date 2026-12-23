import { useEffect } from 'react';
import { AppState } from 'react-native';
import { useRouter } from 'expo-router';
import { useServers } from '../../stores/servers';
import { createForegroundReturnTracker } from '../../net/foregroundTracker';
import { nightClosing, nightTonight, reportToOpen } from './model';
import { markNightOpened, openedNights } from './opened';
import { refreshNight, useNight } from './store';

const ON_MS = 10_000;
const OFF_MS = 60_000;
const CLOSING_MS = 3_000;

/** De quanto em quanto tempo reler: a pergunta da noite tem prazo curto, e o relatório sai em segundos. */
export function nightReadEvery(state: Pick<ReturnType<typeof useNight.getState>, 'machines' | 'awaitingReport'>, nowMs: number): number {
  if (state.awaitingReport || nightClosing(state.machines)) return CLOSING_MS;
  return nightTonight(state.machines, nowMs) ? ON_MS : OFF_MS;
}

/**
 * Acompanha o modo noite com o app na frente e abre o relatório uma vez: na primeira olhada depois que o modo acabou,
 * ou assim que ficar pronto para quem desligou por aqui.
 */
export function useNightWatch(enabled: boolean): void {
  const router = useRouter();
  const servers = useServers((s) => s.servers);
  const keys = servers.map((server) => `${server.id}:${server.disabled ? 0 : 1}`).join('|');
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async (fresh = false) => {
      clearTimeout(timer);
      await refreshNight(fresh);
      if (!alive || !tracker.isForeground()) return;
      const state = useNight.getState();
      const report = reportToOpen(state.machines, openedNights(), Date.now());
      if (state.awaitingReport && !nightClosing(state.machines)) useNight.setState({ awaitingReport: false });
      if (report) {
        markNightOpened(report);
        const href = { pathname: '/night-report', params: { id: report } } as never;
        if (state.sheetOpen) router.replace(href); else router.push(href);
      }
      clearTimeout(timer);
      timer = setTimeout(() => void tick(), nightReadEvery(useNight.getState(), Date.now()));
    };
    const tracker = createForegroundReturnTracker(AppState.currentState ?? 'active');
    void tick();
    // Ligar ou desligar aqui muda o ritmo na hora, sem esperar a próxima leitura.
    const unsubscribe = useNight.subscribe((state, before) => {
      if (state.busy === null && before.busy !== null) { clearTimeout(timer); timer = setTimeout(() => void tick(), nightReadEvery(state, Date.now())); }
    });
    const subscription = AppState.addEventListener('change', (state) => {
      const { enteredBackground, returnedFromBackground } = tracker.onChange(state);
      if (enteredBackground) clearTimeout(timer);
      if (returnedFromBackground) void tick(true);
    });
    return () => { alive = false; clearTimeout(timer); unsubscribe(); subscription.remove(); };
  }, [enabled, keys, router]);
}
