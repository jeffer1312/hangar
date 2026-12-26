import { memo, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { AppState, View } from 'react-native';
import { useIsFocused } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  computerGoal, computerStopReason, getToolProgress, hasComputerSteps, reachedAgent, splitComputerSteps, type ChatEvent, type EtapaFerramenta,
} from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useOnScreen } from '../../ui/onScreen';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import type { MessageRow } from '../conversationProjection';
import { ComputerRunView, type ComputerRunPhase } from './ComputerRunView';

const READ_MS = 2000;

interface Run {
  steps: EtapaFerramenta[];
  startedAt: number | null;
  /** Respostas vazias seguidas: a chamada pode não ter gravado a primeira etapa ainda. */
  empties: number;
  loaded: boolean;
  /** Lida depois de acabar: não muda mais. */
  ended: boolean;
  failed: boolean;
  /** Escolha da pessoa; sem ela, aberto enquanto roda ou se parou. */
  open?: boolean;
  all?: boolean;
}
const EMPTY: Run = { steps: [], startedAt: null, empties: 0, loaded: false, ended: false, failed: false };
// A lista desmonta a linha fora da tela: o que já foi lido e a escolha de abrir ficam aqui, pelo id da chamada.
// ponytail: teto fixo de entradas, a mais antiga sai primeiro.
const RUNS_KEPT = 200;
const kept = new Map<string, Run>();
function keep(id: string, change: Partial<Run>): Run {
  const next = { ...(kept.get(id) ?? EMPTY), ...change };
  kept.delete(id);
  kept.set(id, next);
  if (kept.size > RUNS_KEPT) kept.delete(kept.keys().next().value as string);
  return next;
}

/** As chamadas do turno atual ainda sem resultado. As linhas dizem quais são, e só então os eventos são lidos, do fim até
 *  elas: a mensagem que encerrou o turno pode estar oculta na conversa, e ler tudo a cada evento que chega pesaria. */
export function openComputerRuns(rows: readonly MessageRow[], events: readonly ChatEvent[]): string[] {
  const unanswered = new Set<string>();
  for (let i = rows.length - 1; i >= 0; i--) {
    const row = rows[i];
    if (row.type === 'event' && reachedAgent(row.ev)) break;
    if (row.type === 'computer' && row.ev.tool_use_id && !row.resultOf?.(row.ev)) unanswered.add(row.ev.tool_use_id);
  }
  const open: string[] = [];
  for (let i = events.length - 1; i >= 0 && unanswered.size > open.length; i--) {
    const ev = events[i];
    if (reachedAgent(ev)) break;
    if (ev.kind === 'tool_use' && unanswered.has(ev.tool_use_id ?? '')) open.push(ev.tool_use_id!);
  }
  return open;
}

function useAppActive(): boolean {
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  return active;
}

/** Uma chamada do Computer Use na conversa, com as etapas lidas do servidor. Sem etapas separadas, fica o `fallback`. */
export const ComputerRun = memo(function ComputerRun({ use, result, live, sessionName, serverId, onOpen, onExpand, onPlain, fallback }: {
  use: ChatEvent;
  result: ChatEvent | null;
  /** O turno desta chamada ainda está aberto. */
  live: boolean;
  sessionName: string;
  serverId: string;
  onOpen: (use: ChatEvent) => void;
  onExpand?: () => void;
  /** Avisa quando a chamada troca entre o cartão de etapas e o desenho comum. */
  onPlain?: (id: string, plain: boolean) => void;
  fallback: ReactNode;
}) {
  const id = use.tool_use_id ?? '';
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // O objeto do servidor muda a cada atualização da store e recomeçaria a leitura.
  const latestServer = useRef(server);
  latestServer.current = server;
  const { ref, onLayout, visible } = useOnScreen();
  const parentPaused = useContext(WorkingMarkPaused);
  const focused = useIsFocused();
  const active = useAppActive();
  const watched = visible && focused && active && !parentPaused && !!server;
  const running = live && !result;
  const [run, setRun] = useState(() => kept.get(id) ?? EMPTY);
  const [freshFrom, setFreshFrom] = useState(Infinity);

  useEffect(() => {
    if (!watched || (!running && kept.get(id)?.ended)) return;
    let alive = true;
    // A primeira leitura traz o que já tinha acontecido: isso não é animado.
    let first = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = async () => {
      try {
        const steps = await getToolProgress(sessionName, id, latestServer.current);
        if (!alive) return;
        const before = kept.get(id) ?? EMPTY;
        const had = splitComputerSteps(before.steps, running).done.length;
        if (!first && splitComputerSteps(steps, running).done.length > had) setFreshFrom(had);
        first = false;
        const age = steps[0]?.age_s;
        setRun(keep(id, {
          steps: steps.length ? steps : before.steps,
          startedAt: before.startedAt ?? (age == null ? null : Date.now() - age * 1000),
          empties: steps.length ? 0 : before.empties + 1,
          loaded: true, ended: !running, failed: false,
        }));
        if (!running) return;
      } catch (e) {
        if (!alive) return;
        if (!kept.get(id)?.failed) console.warn('ComputerRun: steps not read', e);
        setRun(keep(id, { failed: true }));
      }
      timer = setTimeout(read, READ_MS);
    };
    void read();
    return () => { alive = false; clearTimeout(timer); };
  }, [watched, running, id, sessionName]);

  const steps = run.steps;
  const has = hasComputerSteps(steps);
  const plain = !has && (steps.length > 0 || run.empties > 1 || (!running && (run.ended || run.failed)));
  useEffect(() => { onPlain?.(id, plain); }, [onPlain, id, plain]);
  const reason = result ? computerStopReason(result.result ?? '', !!result.is_error) : null;
  const phase: ComputerRunPhase = running ? 'running' : result && reason === null ? 'done' : 'stopped';
  const open = run.open ?? phase !== 'done';
  const start = steps[0]?.t ?? null;
  const end = result?.ts ?? steps[steps.length - 1]?.t ?? null;
  const { goal, machine } = computerGoal(use.tool_input);
  const toggle = () => {
    if (!open) onExpand?.();
    setFreshFrom(Infinity);
    setRun(keep(id, { open: !open }));
  };
  return (
    <View ref={ref} onLayout={onLayout} collapsable={false}>
      {plain ? fallback
        // Acabou antes de ser lida: qual dos dois desenhos vale só a resposta diz, e o errado piscaria.
        : !has && !running && !run.loaded ? <View style={styles.unread} />
          : <WorkingMarkPaused.Provider value={!watched}>
            <ComputerRunView phase={phase} goal={goal} machine={machine} steps={steps} since={run.startedAt}
              seconds={start !== null && end !== null ? Math.max(0, end - start) : null} reason={reason ?? ''} open={open} all={run.all} freshFrom={freshFrom}
              onToggle={toggle} onShowAll={() => { onExpand?.(); setRun(keep(id, { all: true })); }} onAnswer={() => onOpen(use)} />
          </WorkingMarkPaused.Provider>}
    </View>
  );
});

const styles = StyleSheet.create({ unread: { height: 44 } });
