import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useFocusEffect } from 'expo-router';
import { dreamerMissingText, dreamFailure, dreamUncounted, getDreamConfig, getDreamStatus, openDreamEvents, pickDreamer, putDreamConfig, stopDream, type DreamConfig,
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
  const own = useMemo(() => ownServers(saved), [saved]);
  // A desligada neste app fica fora da escolha; se for ela que sonha, a tela diz o nome dela.
  const servers = useMemo(() => own.filter((s) => !s.disabled && !s.ephemeral), [own]);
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
  const known = useRef<Record<string, Omit<DreamMachine, 'id' | 'label' | 'machineId'>>>({});
  // De quem é a tela agora, e se o estado dela já veio: é o que segue à vista quando ela cai.
  const shown = useRef<{ id: string | null; read: boolean }>({ id: null, read: false });
  // O id da que sonhava até a última leitura, mesmo a que não respondeu.
  const held = useRef<string | null>(null);
  // Máquinas que não gravaram a última escolha: ela vale em todas.
  const [unconfirmed, setUnconfirmed] = useState<string[]>([]);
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
    // Releitura com a tela já montada é calada: nada de "carregando" nem de girar o puxar. O aviso de dados antigos fica até
    // a resposta.
    if (!quiet) {
      if (!loaded.current) setLoading(true);
      if (!shown.current.id) setError('');
      if (!shown.current.read) setStatusError('');
      tries.current = 0;
    }
    // As máquinas entram conforme respondem; `reads` fica só com as leituras que faltam.
    const reads = new Map<string, Promise<void>>();
    for (const s of servers) {
      known.current[s.id] = { ...known.current[s.id], pending: true, countError: undefined };
      reads.set(s.id, getDreamConfig(s).then((config) => {
        if (!live()) return;
        known.current[s.id] = { ...known.current[s.id], config, error: undefined, pending: false };
        setConfigs((c) => ({ ...c, [s.id]: config }));
        setFailures((f) => { const next = { ...f }; delete next[s.id]; return next; });
        setUnconfirmed((list) => (list.includes(s.id) ? list.filter((id) => id !== s.id) : list));
      }, (e: unknown) => {
        if (!live()) return;
        known.current[s.id] = { ...known.current[s.id], error: dreamFailure(e), pending: false };
        setFailures((f) => ({ ...f, [s.id]: dreamFailure(e) }));
      }).then(() => { reads.delete(s.id); }));
    }
    const machines = (): DreamMachine[] => servers.map((s) => ({ id: s.id, label: s.label, machineId: s.lan?.id, ...known.current[s.id] }));
    const off = own.filter((s) => s.disabled && !s.ephemeral).map((s): DreamMachine => ({ id: s.id, label: s.label, machineId: s.lan?.id }));
    // Quem falha na contagem fica sem número: o empate segue, com o motivo de cada uma.
    const countProjects = (ids: string[]) => Promise.all(servers.filter((s) => ids.includes(s.id)).map(async (s) => {
      const counted = await getDreamStatus(s).then(({ projects }) => ({ projectsOn: projects.filter((p) => p.enabled).length }),
        (e: unknown) => ({ countError: dreamFailure(e) }));
      if (live()) known.current[s.id] = { ...known.current[s.id], ...counted };
    }));
    const decide = async (): Promise<DreamerPick> => {
      for (let counted = false; ;) {
        const pick = pickDreamer(machines(), held.current);
        if (pick.kind === 'waiting' && reads.size) await Promise.race(reads.values());
        else if (pick.kind === 'tied' && !counted) { counted = true; await countProjects(pick.ids); }
        else return pick;
        if (!live()) return pick;
      }
    };
    // Sem nenhuma escolhida, a ativa, onde a escolha começa; desligada neste app, ela não serve.
    const idOf = (pick: DreamerPick) => (pick.kind === 'found' ? pick.id
      : pick.kind === 'unset' && servers.some((s) => s.id === active.id) ? active.id : null);
    // O que era de outra máquina sai na hora: a lista de uma nunca aparece com as ações da outra.
    const show = (id: string | null) => {
      if (shown.current.id === id) return;
      shown.current = { id, read: false };
      setDreamerId(id); setData(null); setStatusError('');
    };
    const pick = await decide();
    if (!live()) return;
    const id = idOf(pick);
    held.current = pick.kind === 'found' ? known.current[pick.id]?.config?.machine ?? null : pick.kind === 'missing' ? pick.machine : null;
    // Resposta que chega depois e muda a escolha refaz a leitura.
    const late = () => {
      if (!reads.size) return;
      void Promise.all(reads.values()).then(() => { if (live() && focused.current && idOf(pickDreamer(machines(), held.current)) !== id) void loadRef.current(true); });
    };
    if (id === null) {
      const machine = pick.kind === 'missing' ? pick.machine : null;
      const all = machines();
      // A que já estava na tela e caiu segue nela, com os dados marcados como antigos.
      const fell = machine === null ? undefined : all.find((x) => x.id === shown.current.id && x.config?.this_machine === machine);
      if (!fell) show(null);
      setMissing(machine ?? '');
      setError(fell ? m.dream_machine_outdated({ machine: fell.label, error: fell.error ?? '' })
        : pick.kind === 'unset' ? m.dream_machine_none()
        : pick.kind === 'tied' ? m.dream_machine_unknown({ error: all.filter((x) => x.countError).map((x) => `${x.label}: ${x.countError}`).join('; ') })
        : dreamerMissingText(machine, all, off));
      setLoading(false);
      again();
      late();
      return;
    }
    setMissing(''); setError('');
    show(id);
    late();
    const dreaming = servers.find((s) => s.id === id)!;
    try {
      const events = eventCount.current;
      const status = await getDreamStatus(dreaming);
      if (!live()) return;
      loaded.current = true; readCount.current++; shown.current.read = true;
      setStatusError(''); setData({ dreamerId: id, status, events });
      if (dreamUncounted(status)) again(); else tries.current = 0;
    } catch (e) {
      if (!live()) return;
      setStatusError(dreamFailure(e));
      again();
    } finally {
      if (live()) setLoading(false);
    }
  }, [active, own, servers]);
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
  const chosen = missing || (config && config.machine === config.this_machine ? config.machine : '');
  const status = data && statusId ? data.status : null;
  /** O que está na tela é da última leitura boa: de qual máquina e por que ela não veio de novo. */
  const outdated = !config || !dreamer ? '' : error || (status && statusError ? m.dream_machine_outdated({ machine: dreamer.label, error: statusError }) : '');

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
  const labelOf = useCallback((machine: string) => machineLabel(own, configs, machine), [own, configs]);

  /**
   * Ação da pessoa: uma por vez, toast com vibração no resultado e releitura antes de responder, para quem espera
   * já ver o valor do servidor. Texto devolvido = falha parcial. `false` = falhou ou foi recusada.
   * `success` como função: o aviso depende da resposta, e quem chamou o mostra.
   */
  const act = useCallback(async (action: () => Promise<unknown>, success?: string | (() => void)): Promise<boolean> => {
    if (operation.current) return false;
    operation.current = true; setBusy(true);
    try {
      const failed = await action();
      if (typeof failed === 'string') { toast.erro(failed); return false; }
      if (typeof success === 'function') success(); else if (success) toast.ok(success); else haptic.success();
      return true;
    } catch (e) {
      toast.erro(dreamFailure(e));
      return false;
    } finally {
      operation.current = false; setBusy(false);
      await load();
    }
  }, [load]);

  /** A resposta de uma gravação vale na hora, e a leitura que saiu antes dela não a desfaz. */
  const storeConfig = useCallback((serverId: string, reply: DreamConfig) => {
    generation.current++;
    known.current[serverId] = { ...known.current[serverId], config: reply, error: undefined };
    setConfigs((c) => ({ ...c, [serverId]: reply }));
  }, []);

  /** A escolha vai a todas as máquinas: cada uma decide sozinha se é ela que sonha. */
  const chooseMachine = useCallback((serverId: string) => {
    const machine = known.current[serverId]?.config?.this_machine;
    if (!machine) return;
    void act(async () => {
      const replies = await Promise.allSettled(servers.map((s) => putDreamConfig(s, { machine })));
      const failed = servers.filter((s, i) => {
        const reply = replies[i];
        // A que não confirmou não disputa com a escolha nova pelo que dizia antes.
        known.current[s.id] = reply.status === 'fulfilled' ? { ...known.current[s.id], config: reply.value, error: undefined }
          : { ...known.current[s.id], error: dreamFailure(reply.reason) };
        return reply.status === 'rejected';
      });
      held.current = machine;
      setUnconfirmed(failed.map((s) => s.id));
      return failed.length ? failed.map((s) => m.dream_machine_unconfirmed({ server: s.label })).join('\n') : undefined;
    });
  }, [act, servers]);

  /** A máquina de onde uma rodada foi aberta: ela só existe lá, mesmo que outra passe a sonhar. */
  const serverOf = (id: string | undefined): Server | null => servers.find((s) => s.id === id) ?? dreamer;

  const stop = useCallback(() => {
    const server = dreamerRef.current;
    if (server) void act(() => stopDream(server));
  }, [act]);

  return {
    servers, dreamer, serverOf, labelOf, act, storeConfig, busy, loading, refreshing, refresh, error, outdated, reload: load, failures, reads: readCount,
    // Com mais de uma máquina, o motivo diz de qual é.
    statusError: statusError && m.dream_status_failed({ error: servers.length > 1 && dreamer ? `${dreamer.label}: ${statusError}` : statusError }),
    configs, config, chosen, unconfirmed, chooseMachine, status, progress, finished, stop,
  };
}

export type Dream = ReturnType<typeof useDream>;
