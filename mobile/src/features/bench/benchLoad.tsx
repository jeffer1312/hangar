import { useCallback, useRef, useState, type ReactNode } from 'react';
import { Text } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useFocusEffect } from 'expo-router';
import { errorText, getBenchOverview, newerRevision, type BenchOverview, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors } from '../config/colors';
import { keptGet, keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { haptic } from '../../ui/haptics';
import { useBenchFeed, useBenchFeedStale } from './benchFeed';
import type { Load } from './BenchParts';

// Leitura, ação e os estados delas nas telas da bancada: comparação e duelo.
type LoadOptions = { refresh?: string; failure?: (e: unknown) => string };

/** Lê ao focar a tela e quando `key` (o que se lê) ou `refresh` (só reler) mudam; a resposta de uma leitura que já não é
 * a última não entra. */
export function useLoad<T>(read: (() => Promise<T>) | null, key: string, { refresh = '', failure = errorText }: LoadOptions = {}): [Load<T>, () => void] {
  const [state, setState] = useState<{ key: string; load: Load<T> }>({ key, load: { kind: 'loading' } });
  const seq = useRef(0);
  const latest = useRef({ read, key, failure });
  latest.current = { read, key, failure };
  const run = useCallback(() => {
    const id = ++seq.current;
    const { read: current, key: at, failure: fail } = latest.current;
    // Sem leitura, o que era de outra chave sai.
    if (!current) { setState({ key: at, load: { kind: 'loading' } }); return; }
    // Reler a mesma chave mantém o que já aparece (voltar à tela não pisca "carregando"); outra chave não herda o dado.
    setState((prev) => (prev.key === at && prev.load.kind === 'ok' ? prev : { key: at, load: { kind: 'loading' } }));
    // Releitura que falha mantém o que já aparece; a camada da API já leva a falha ao diário.
    current().then((data) => { if (id === seq.current) setState({ key: at, load: { kind: 'ok', data } }); },
      (e: unknown) => { if (id === seq.current) setState((prev) => (prev.key === at && prev.load.kind === 'ok' ? prev : { key: at, load: { kind: 'error', text: fail(e) } })); });
  }, []);
  // Ao focar e a cada `key` ou `refresh` novo: voltar à tela mostra o andamento na hora.
  useFocusEffect(useCallback(() => { run(); }, [key, refresh, run]));
  // Entre a troca da chave e a leitura nova, o dado da anterior não aparece.
  return [state.key === key ? state.load : { kind: 'loading' }, run];
}

// Servidor de antes da bancada não tem a rota do overview: o texto diz para atualizar, não "falhou". Nas outras leituras
// o 404 é da rodada ou do caso que não existe.
const overviewFailure = (e: unknown) => ((e as { status?: number } | null)?.status === 404 ? m.native_bench_old_server() : errorText(e));

/** O que a bancada tem agora, relido quando o evento diz que algo mudou. `progress`: também a cada execução que termina. */
export function useOverview(server: Server, { progress = false } = {}) {
  const feed = useBenchFeed(server.id);
  // A queda do stream relê: o andamento volta a vir da leitura, não do último evento.
  const stale = useBenchFeedStale(server.id);
  // O fim de uma comparação muda a lista e as tarefas para revisar: relê tudo.
  const finishedKey = feed?.finished ? `${feed.finished.run_id}:${feed.finished.state}` : '';
  const key = `${server.id}|${server.baseUrl}`;
  const refresh = `${finishedKey}|${feed && !feed.active ? 'idle' : 'busy'}|${stale ? 'stale' : 'live'}`;
  // Voto dado noutro aparelho muda a contagem do duelo na lista, e mais nada desta leitura.
  const votes = feed?.duel ? `${feed.duel.run_id}:${feed.duel.revision}` : '';
  const done = progress && feed?.active ? `${feed.active.run_id}:${feed.active.state}:${feed.active.done}` : '';
  const [overview, reload] = useLoad<BenchOverview>(() => getBenchOverview(server), key, { refresh: `${refresh}|${votes}|${done}`, failure: overviewFailure });
  const data = overview.kind === 'ok' ? overview.data : null;
  // O evento é mais novo que a leitura: quando chegou, é ele quem diz a rodada ativa.
  return { feed, overview, reload, refresh, key, data, active: feed ? feed.active : data?.active ?? null };
}

export interface ActionState<A extends string> { busy: A | null; error: string | null }
const IDLE = { busy: null, error: null };

/** A ação em curso e o erro dela, guardados fora da tela. `reloadOn`: relê sempre no fim, ou só quando falhou. */
export function useBenchAction<A extends string>(server: Server, field: string, reload: () => void,
  { failure, reloadOn = 'always' }: { failure: (e: unknown) => string; reloadOn?: 'always' | 'error' },
): [ActionState<A>, (name: A, work: () => Promise<void>) => Promise<void>] {
  const key = useKeptPage('bench', serverScope(server))(field);
  const [state] = useKept<ActionState<A>>(key, IDLE);
  const run = async (name: A, work: () => Promise<void>) => {
    if (keptGet<ActionState<A>>(key, IDLE).busy) return;
    keptSet<ActionState<A>>(key, { busy: name, error: null });
    let failed = false;
    try {
      await work();
      keptSet<ActionState<A>>(key, IDLE);
      haptic.success();
    } catch (e) {
      failed = true;
      keptSet<ActionState<A>>(key, { busy: null, error: failure(e) });
      haptic.error();
    }
    if (failed || reloadOn === 'always') reload();
  };
  return [state, run];
}

/** Uma votação às cegas aberta, que outro aparelho também pode andar: vale a mais nova entre o que a tela leu e o que as ações daqui devolveram.
 *  `failure`: a frase e, quando a recusa a traz, a votação de agora. `refresh`: o que mais manda reler. */
export function useBallot<T extends { revision: number }, A extends string>(server: Server, runId: string, { name, read, failure, refresh }: {
  name: 'duel' | 'request'; read: (server: Server, runId: string) => Promise<T>; failure: (e: unknown) => { text: string; ballot: T | null }; refresh: string;
}) {
  const feed = useBenchFeed(server.id);
  const stale = useBenchFeedStale(server.id);
  const actedKey = useKeptPage('bench', serverScope(server))(`${name}:${runId}`);
  const [acted] = useKept<T | null>(actedKey, null);
  const adopt = (next: T) => keptSet<T | null>(actedKey, (prev: T | null) => newerRevision<T>(prev, next), null);
  const [step, run] = useBenchAction<A>(server, `${name}-step:${runId}`, () => reload(), {
    failure: (e) => {
      const { text, ballot } = failure(e);
      if (ballot) adopt(ballot);
      return text;
    },
    // A resposta já é a votação depois da ação.
    reloadOn: 'error',
  });
  /** `null`: a ação não devolve a votação. */
  const act = (action: A, work: () => Promise<T | null>) => void run(action, async () => {
    const next = await work();
    if (next) adopt(next);
  });
  // A ação daqui também gera aviso: só a revisão que a resposta dela não trouxe manda reler.
  const told = feed?.duel?.run_id === runId ? feed.duel.revision : 0;
  const reread = useRef(0);
  if (!step.busy && told > (acted?.revision ?? 0)) reread.current = told;
  const ended = feed?.finished?.run_id === runId ? feed.finished.state : '';
  const [load, reload] = useLoad<T>(() => read(server, runId), `${server.id}|${server.baseUrl}|${runId}`,
    { refresh: `${reread.current}|${refresh}|${ended}|${stale ? 'stale' : 'live'}`, failure: (e) => failure(e).text });
  return { ballot: newerRevision<T>(load.kind === 'ok' ? load.data : null, acted), load, reload, step, act };
}

/** `flush`: dentro de um cartão, que já tem o recuo dele. */
export function Notice({ text, error = false, flush = false }: { text: string; error?: boolean; flush?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text selectable accessibilityRole={error ? 'alert' : undefined} accessibilityLiveRegion="polite"
    style={[flush ? styles.small : styles.notice, { color: error ? theme.tokens.status.error : c.text }]}>{text}</Text>;
}

export function Status<T>({ load, retry, children }: { load: Load<T>; retry: () => void; children: (data: T) => ReactNode }) {
  if (load.kind === 'loading') return <MachineHelp>{m.comum_carregando()}</MachineHelp>;
  if (load.kind === 'error') return <><Notice text={load.text} error /><MachineGroup><MachineRow title={m.orq_panel_retry()} action onPress={retry} /></MachineGroup></>;
  return <>{children(load.data)}</>;
}

const styles = StyleSheet.create((theme) => ({
  notice: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.sm },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
}));
