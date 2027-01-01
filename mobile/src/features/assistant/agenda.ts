import { useCallback, useEffect, useReducer, useRef } from 'react';
import { AppState } from 'react-native';
import { getAssistantAgenda, isAgendaToday, type AssistantAgenda, type Server } from '@hangar/core';
import { useLatestRead } from './OpenCardsList';

export const AGENDA_REREAD_MS = 5 * 60_000;

export interface AgendaRead {
  /** `null` também depois que o dia vira: a de ontem não passa pela de hoje. */
  agenda: AssistantAgenda | null; error: string;
  load: (byPerson?: boolean) => Promise<void>;
  /** A pessoa foi mexer na conexão: a próxima leitura não aceita o que a máquina guardou antes, e a falha dela aparece. */
  expectChange: () => void;
}

/** `today`: era de hoje ao chegar; com o relógio do aparelho errado nunca é, e aí vale o que a máquina disse. */
interface Kept { agenda: AssistantAgenda; today: boolean }
const holds = (kept: Kept | null) => !!kept && (!kept.today || isAgendaToday(kept.agenda, Date.now()));

/** A agenda de hoje. Com `active` (a peça à vista) ela se lê na hora, a cada cinco minutos, na volta ao app e quando o dia vira. */
export function useAgenda(server: Server, active: boolean): AgendaRead {
  const fresh = useRef(false);
  const { value, error, load: run } = useLatestRead(useCallback(async (): Promise<Kept> => {
    const anew = fresh.current;
    try {
      const agenda = await getAssistantAgenda(server, anew);
      return { agenda, today: isAgendaToday(agenda, Date.now()) };
    } finally { if (anew) fresh.current = false; }
  }, [server]));
  const kept = useRef(value);
  kept.current = value;
  const agenda = value && holds(value) ? value.agenda : null;
  const turned = !!value && !agenda;
  const [, redraw] = useReducer((n: number) => n + 1, 0);
  const expectChange = useCallback(() => { fresh.current = true; }, []);
  const load = useCallback((byPerson = false) => {
    fresh.current ||= byPerson;
    // O compromisso que terminou, e o dia que virou, saem da tela mesmo se esta leitura falhar.
    redraw();
    return run(fresh.current || !holds(kept.current));
  }, [run]);
  useEffect(() => {
    if (!active) return;
    void load();
    const timer = setInterval(() => { if (AppState.currentState === 'active') void load(); }, AGENDA_REREAD_MS);
    const back = AppState.addEventListener('change', (next) => { if (next === 'active') void load(); });
    return () => { clearInterval(timer); back.remove(); };
  }, [active, load, turned]);
  return { agenda, error, load, expectChange };
}
