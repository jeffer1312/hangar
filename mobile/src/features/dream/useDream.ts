import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useFocusEffect } from 'expo-router';
import { dreamerMissingText, dreamFailure, dreamUncounted, getDreamConfig, getDreamStatus, openDreamEvents, pickDreamer, stopDream, type DreamConfig,
  type DreamerPick, type DreamMachine, type DreamProgress, type DreamStatus, type EventSourceLike, type Server } from '@hangar/core';
import { ownServers, useServers } from '../../stores/servers';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';
import { machineLabel } from './useMachineLabels';

/** `events`: quantos eventos ao vivo tinham chegado quando a leitura começou; o andamento dela só vale se nenhum chegou depois. */
type Data = { dreamerId: string; status: DreamStatus; events: number };
/** Espera antes de reler sozinho o que falhou; da terceira vez em diante, sempre a última. */
const RETRY_MS = [3_000, 10_000, 30_000];

/**
 * Configuração, estado e ações do sonho valem na máquina que sonha, achada pela configuração de todas; o servidor ativo só
 * vale quando nenhuma foi escolhida.
 * Relê ao ganhar foco, porque a tela de projeto e a de rodada mudam o estado por baixo.
 */
export function useDream() {
  const saved = useServers((s) => s.servers);
  const servers = useMemo(() => ownServers(saved), [saved]);
  const active = useServers((s) => s.active());
  const [data, setData] = useState<Data | null>(null);
  // Conhecida pela configuração, antes do estado: com o estado fora do ar, os ajustes dela seguem à mão.
  const [dreamerId, setDreamerId] = useState<string | null>(null);
  const [configs, setConfigs] = useState<Record<string, DreamConfig>>({});
  // Motivo de cada máquina cuja configuração não veio: não é o mesmo que "sem sonho configurado".
  const [failures, setFailures] = useState<Record<string, string>>({});
  // A que sonha e não respondeu, pelo id dela; vazio = nenhuma nessa situação.
  const [missing, setMissing] = useState('');
  // O que cada máquina disse, para a escolha não esperar de novo por quem já respondeu.
  const known = useRef<Record<string, Pick<DreamMachine, 'config' | 'error' | 'projectsOn'>>>({});
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState('');
  const [statusError, setStatusError] = useState('');
  const [busy, setBusy] = useState(false);
  const generation = useRef(0);
  const operation = useRef(false);
  const loaded = useRef(false);
  // Contador, não horário: evento e leitura no mesmo milissegundo empatariam.
  const eventCount = useRef(0);
  // Leituras completas que deram certo: quem gravou sabe se a tela já tem o que veio depois da gravação.
  const readCount = useRef(0);
  const retry = useRef<ReturnType<typeof setTimeout> | null>(null);
  const tries = useRef(0);
  // Uma ação pode terminar depois de a pessoa sair da tela: a leitura dela não pode deixar releitura armada.
  const focused = useRef(false);
  const loadRef = useRef<(quiet?: boolean) => Promise<void>>(async () => {});

  /** `quiet`: releitura sozinha, que deixa o erro à vista até dar certo. */
  const load = useCallback(async (quiet = false) => {
    const g = ++generation.current;
    const live = () => g === generation.current;
    if (retry.current) clearTimeout(retry.current);
    retry.current = null;
    const again = () => {
      if (!focused.current) return;
      retry.current = setTimeout(() => void loadRef.current(true), RETRY_MS[Math.min(tries.current++, RETRY_MS.length - 1)]);
    };
    if (!active || active.invite) { setLoading(false); setError(m.dream_load_error()); return; }
    // Releitura com a tela já montada é calada: nada de "carregando" nem de girar o puxar.
    if (!quiet) {
      if (!loaded.current) setLoading(true);
      setError(''); setStatusError('');
      tries.current = 0;
    }
    // As máquinas entram conforme respondem; `reads` fica só com as leituras que faltam.
    const reads = new Map<string, Promise<void>>();
    for (const s of servers) {
      reads.set(s.id, getDreamConfig(s).then((config) => {
        if (!live()) return;
        known.current[s.id] = { ...known.current[s.id], config, error: undefined };
        setConfigs((c) => ({ ...c, [s.id]: config }));
        setFailures((f) => { const next = { ...f }; delete next[s.id]; return next; });
      }, (e: unknown) => {
        if (!live()) return;
        known.current[s.id] = { ...known.current[s.id], error: dreamFailure(e) };
        setFailures((f) => ({ ...f, [s.id]: dreamFailure(e) }));
      }).then(() => { reads.delete(s.id); }));
    }
    const all = (): DreamMachine[] => servers.map((s) => ({ id: s.id, label: s.label, machineId: s.lan?.id, ...known.current[s.id] }));
    // Máquina desligada no app que não responde não impede de saber qual sonha.
    const machines = () => all().filter((x, i) => !(servers[i].disabled && x.error && !x.config));
    const decide = async (): Promise<DreamerPick> => {
      for (;;) {
        const pick = pickDreamer(machines());
        // A que sonha vale pela resposta de agora; sem saber qual é, espera quem falta.
        const wait = pick.kind === 'found' ? reads.get(pick.id) : pick.kind === 'tied' ? countProjects(pick.ids)
          : reads.size ? Promise.race(reads.values()) : undefined;
        if (!wait) return pick;
        await wait;
        if (!live()) return pick;
      }
    };
    const countProjects = async (ids: string[]) => {
      await Promise.all(servers.filter((s) => ids.includes(s.id)).map(async (s) => {
        const { projects } = await getDreamStatus(s);
        known.current[s.id] = { ...known.current[s.id], projectsOn: projects.filter((p) => p.enabled).length };
      }));
    };
    const idOf = (pick: DreamerPick) => (pick.kind === 'found' ? pick.id : pick.kind === 'unset' ? active.id : null);
    const giveUp = (text: string) => { setError(text); setLoading(false); again(); };
    let pick: DreamerPick;
    try {
      pick = await decide();
    } catch (e) {
      if (live()) giveUp(m.dream_machine_unknown({ error: dreamFailure(e) }));
      return;
    }
    if (!live()) return;
    const id = idOf(pick);
    if (id === null) {
      // Sem a máquina que sonha, a lista de outra não entra no lugar.
      const machine = pick.kind === 'missing' ? pick.machine : null;
      setMissing(machine ?? ''); setDreamerId(null); setData(null);
      giveUp(dreamerMissingText(machine, all()));
      return;
    }
    setMissing('');
    // Resposta que chega depois e muda a escolha refaz a leitura.
    if (reads.size) {
      void Promise.all(reads.values()).then(() => { if (live() && focused.current && idOf(pickDreamer(machines())) !== id) void loadRef.current(true); });
    }
    const failed = known.current[id]?.error;
    if (failed) { giveUp(`${m.dream_load_error()} · ${failed}`); return; }
    setError('');
    const dreaming = servers.find((s) => s.id === id) ?? active;
    // Trocar de máquina espera o estado da nova: a lista de uma nunca aparece com as ações da outra.
    setDreamerId((shown) => shown ?? id);
    try {
      const events = eventCount.current;
      const status = await getDreamStatus(dreaming);
      if (!live()) return;
      loaded.current = true; readCount.current++;
      setDreamerId(id); setStatusError(''); setData({ dreamerId: id, status, events });
      if (dreamUncounted(status)) again(); else tries.current = 0;
    } catch (e) {
      if (!live()) return;
      setDreamerId(id); setStatusError(m.dream_status_failed({ error: dreamFailure(e) }));
      again();
    } finally {
      if (live()) setLoading(false);
    }
  }, [active, servers]);
  loadRef.current = load;

  useFocusEffect(useCallback(() => {
    focused.current = true;
    void load();
    return () => { focused.current = false; generation.current++; if (retry.current) clearTimeout(retry.current); retry.current = null; };
  }, [load]));

  /** Só o gesto de puxar gira o indicador. */
  const refresh = useCallback(async () => {
    setRefreshing(true);
    try { await load(); } finally { setRefreshing(false); }
  }, [load]);

  // De quem é o estado na tela; sem estado da máquina que sonha, também não há andamento a acompanhar.
  const statusId = data?.dreamerId === dreamerId ? dreamerId : null;
  const dreamer: Server | null = dreamerId ? servers.find((s) => s.id === dreamerId) ?? null : null;
  const config = dreamer ? configs[dreamer.id] ?? null : null;
  /** O id da máquina que sonha, mesmo a que não respondeu; vazio = nenhuma escolhida, ou não se sabe. */
  const chosen = config && config.machine === config.this_machine ? config.machine : missing;

  // Andamento ao vivo da máquina que sonha, só com a tela em foco. `finished` guarda o retrato da rodada
  // que acabou enquanto a tela estava aberta: é ele que mostra "Sonhou há…" ou "O sonho parou".
  const [progress, setProgress] = useState<DreamProgress | null>(null);
  const [finished, setFinished] = useState<DreamProgress | null>(null);
  const latest = useRef<DreamProgress | null>(null);
  // Vale o mais novo: status lido antes do último evento ao vivo não passa por cima dele, e rodada que o evento
  // deu por acabada nunca volta pelo status.
  const ended = useRef<string | null>(null);
  // Outra máquina sonhando: nada da rodada da anterior vale para ela. Vem antes do efeito do status, que roda
  // em seguida no mesmo commit e aplica o andamento da máquina nova.
  useEffect(() => {
    latest.current = null; ended.current = null;
    setProgress(null); setFinished(null);
  }, [statusId]);
  // Por leitura, não por valor: dois status seguidos com `null` aplicam os dois.
  useEffect(() => {
    if (!data || data.events !== eventCount.current) return;
    const next = data.status.progress ?? null;
    if (next?.run_id && next.run_id === ended.current) return;
    latest.current = next;
    setProgress(next);
  }, [data]);
  const dreamerRef = useRef(dreamer);
  dreamerRef.current = dreamer;
  useFocusEffect(useCallback(() => {
    const server = dreamerRef.current;
    if (!server || !statusId) return;
    let alive = true;
    let attempt = 0;
    let reopen: ReturnType<typeof setTimeout> | null = null;
    let source: EventSourceLike | null = null;
    const onEvent = (next: DreamProgress | null) => {
      attempt = 0;
      eventCount.current++;
      const before = latest.current;
      latest.current = next;
      setProgress(next);
      if (next) { if (before?.run_id !== next.run_id) setFinished(null); return; }
      // A rodada acabou: o retrato final fica na tela e a lista relê os últimos sonhos.
      if (before) { ended.current = before.run_id; setFinished(before); void loadRef.current(); }
    };
    const open = () => {
      source = openDreamEvents(server, onEvent);
      // Caiu (rede, servidor reiniciando, silêncio): reabre com espera crescente e relê o status.
      source.onerror = () => {
        source?.close();
        source = null;
        if (!alive || reopen) return;
        reopen = setTimeout(() => {
          reopen = null;
          if (!alive) return;
          void loadRef.current(true);
          open();
        }, [1000, 2000, 5000, 10000][Math.min(attempt++, 3)]);
      };
    };
    open();
    return () => { alive = false; if (reopen) clearTimeout(reopen); source?.close(); };
  }, [statusId]));
  const labelOf = useCallback((machine: string) => machineLabel(servers, configs, machine), [servers, configs]);

  /**
   * Ação da pessoa: uma por vez, toast com vibração no resultado e releitura antes de responder, para quem espera
   * já ver o valor do servidor. Texto devolvido = falha parcial. `false` = falhou ou foi recusada.
   */
  const act = useCallback(async (action: () => Promise<unknown>, success?: string): Promise<boolean> => {
    if (operation.current) return false;
    operation.current = true; setBusy(true);
    try {
      const failed = await action();
      if (typeof failed === 'string') { toast.erro(failed); return false; }
      if (success) toast.ok(success); else haptic.success();
      return true;
    } catch (e) {
      toast.erro(dreamFailure(e));
      return false;
    } finally {
      operation.current = false; setBusy(false);
      await load();
    }
  }, [load]);

  const stop = useCallback(() => {
    const server = dreamerRef.current;
    if (server) void act(() => stopDream(server));
  }, [act]);

  return {
    servers, dreamer, labelOf, act, busy, loading, refreshing, refresh, error, statusError, reload: load, failures, reads: readCount,
    configs, config, chosen, status: data && statusId ? data.status : null,
    progress, finished, stop,
  };
}

export type Dream = ReturnType<typeof useDream>;
