import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from 'react';
import { useFocusEffect } from 'expo-router';
import {
  errorText, getDreamRuns, memoryActivity, memoryPlaces, memorySettings, memoryStats, type DreamRunSummary, type MemoryActivity,
  type MemoryConfig, type MemoryConfigChange, type MemoryPlaces, type MemoryStats, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { toast } from '../../ui/Toast';

/** Estado de cada bloco: `off` = memória desligada, nada a ler. */
export type Load<T> = { kind: 'loading' } | { kind: 'off' } | { kind: 'error'; text: string } | { kind: 'ok'; data: T };

const statusOf = (e: unknown) => (e as { status?: number } | null)?.status;
// Servidor de antes da página nova não tem as rotas: o texto diz para atualizar, não "falhou".
export const failure = (e: unknown) => (statusOf(e) === 404 || statusOf(e) === 405 ? m.memory_beta_old() : errorText(e));

const owned = (server: Server | null) => (server && !server.invite && !server.disabled && !server.removed && !server.ephemeral ? server : null);

/** O servidor ativo do app, quando a página pode falar com ele como dono; com `serverId`, esse servidor, mesmo que o ativo mude. */
export function useMemoryServer(serverId?: string): Server | null {
  return owned(useServers((s) => (serverId ? s.servers.find((x) => x.id === serverId) ?? null : s.active())));
}

/** O mesmo servidor do `useMemoryServer`, lido fora do render: confere o ativo depois de uma espera. */
export function memoryServerNow(): Server | null {
  return owned(useServers.getState().active());
}

type MemoryBlock = 'places' | 'stats' | 'activity';
const ALL_BLOCKS: readonly MemoryBlock[] = ['places', 'stats', 'activity'];

/**
 * Ajustes, lugares, números da semana e atividade da memória no servidor ativo. Cada bloco carrega e falha por conta própria;
 * resposta de uma leitura que já não é a última não entra.
 * `blocks`: os que a tela mostra; os outros não são lidos. Passe uma constante do módulo: lista nova a cada render relê sem parar.
 */
export function useMemoryPage(server: Server | null, blocks: readonly MemoryBlock[] = ALL_BLOCKS) {
  const [config, setConfigState] = useState<Load<MemoryConfig>>({ kind: 'loading' });
  const configRef = useRef<Load<MemoryConfig>>(config);
  const setConfig = useCallback((next: Load<MemoryConfig>) => {
    configRef.current = next;
    setConfigState(next);
  }, []);
  const [places, setPlaces] = useState<Load<MemoryPlaces>>({ kind: 'loading' });
  const [stats, setStats] = useState<Load<MemoryStats>>({ kind: 'loading' });
  const [activity, setActivity] = useState<Load<MemoryActivity>>({ kind: 'loading' });
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);
  // Gravações têm contagem própria: uma leitura nova não pode descartar o ajuste que o servidor já confirmou.
  const writeSeq = useRef(0);
  // Os blocos de dados têm contagem própria: gravar um ajuste não descarta a leitura deles em curso.
  const dataSeq = useRef(0);

  /** `enabled`: as leituras saem já, mas o resultado só entra quando o ajuste confirma a memória ligada. */
  const loadData = useCallback((target: Server, enabled: Promise<boolean> = Promise.resolve(true)) => {
    const id = ++dataSeq.current;
    const live = () => id === dataSeq.current;
    const read = <T,>(run: () => Promise<T>, set: Dispatch<SetStateAction<Load<T>>>) => {
      const result = run().then((data): Load<T> => ({ kind: 'ok', data }), (e: unknown): Load<T> => ({ kind: 'error', text: failure(e) }));
      void enabled.then(async (on) => {
        if (!on || !live()) return;
        // A releitura mantém o que já aparece; só o bloco sem dados mostra "carregando".
        set((prev) => (prev.kind === 'ok' ? prev : { kind: 'loading' }));
        const next = await result;
        if (live()) set(next);
      });
    };
    if (blocks.includes('places')) read(() => memoryPlaces(target), setPlaces);
    if (blocks.includes('stats')) read(() => memoryStats(target), setStats);
    if (blocks.includes('activity')) read(() => memoryActivity(target), setActivity);
  }, [blocks]);

  const apply = useCallback((target: Server, next: MemoryConfig, reload = true) => {
    setConfig({ kind: 'ok', data: next });
    if (!next.enabled) { ++dataSeq.current; setPlaces({ kind: 'off' }); setStats({ kind: 'off' }); setActivity({ kind: 'off' }); }
    else if (reload) loadData(target);
  }, [setConfig, loadData]);

  const load = useCallback(async () => {
    if (!server) return;
    const id = ++seq.current;
    const settings = memorySettings(server);
    // Os dados não esperam o ajuste chegar para sair.
    loadData(server, settings.then((c) => c.enabled, () => false));
    try {
      const next = await settings;
      if (id === seq.current) apply(server, next, false);
    } catch (e) {
      if (id !== seq.current) return;
      // Sem o ajuste não se sabe se a memória está ligada: os blocos de dados também mostram a falha, com "tentar de novo".
      const failed: Load<never> = { kind: 'error', text: failure(e) };
      setConfig(failed); setPlaces(failed); setStats(failed); setActivity(failed);
    }
  }, [server, apply, loadData, setConfig]);

  useFocusEffect(useCallback(() => {
    void load();
    return () => { ++seq.current; ++dataSeq.current; };
  }, [load]));

  /** Grava um ajuste e mostra o que o servidor devolveu; a falha volta por toast com o motivo. */
  const configFailed = config.kind === 'error';

  const change = useCallback(async (patch: MemoryConfigChange): Promise<boolean> => {
    if (!server) return false;
    const id = ++writeSeq.current;
    // Leitura que saiu antes da gravação traria o ajuste de antes dela.
    ++seq.current;
    setBusy(true);
    try {
      const next = await memorySettings(server, patch);
      if (id !== writeSeq.current) return false;
      // Só ligar, desligar ou trocar o modo de busca muda o que os outros blocos mostram.
      const current = configRef.current;
      if (current.kind === 'ok' && current.data.enabled === next.enabled) {
        setConfig({ kind: 'ok', data: next });
        // Uma releitura no meio da gravação pode já ter trazido o modo novo sem os lugares dele.
        if (next.enabled && patch.semantic !== undefined) loadData(server);
      } else {
        apply(server, next);
      }
      return true;
    } catch (e) {
      if (id === writeSeq.current) toast.erro(failure(e));
      return false;
    } finally {
      if (id === writeSeq.current) setBusy(false);
    }
  }, [server, setConfig, apply, loadData]);

  // Com o ajuste em falha, o "tentar de novo" dos blocos relê o ajuste junto: só ele diz se há dados a ler.
  const reloadData = useCallback(() => {
    if (!server) return;
    if (configFailed) void load(); else loadData(server);
  }, [server, configFailed, load, loadData]);

  return { config, places, stats, activity, busy, load, change, reloadData };
}

/** Rodadas do sonho das duas últimas semanas, na máquina que sonha; `null` enquanto não há resposta ou se ela falhou. */
export function useDreamRuns(dreamer: Server | null) {
  const [runs, setRuns] = useState<DreamRunSummary[] | null>(null);
  const seq = useRef(0);
  // De outra máquina, as rodadas da anterior não ficam na tela.
  useEffect(() => setRuns(null), [dreamer?.id]);
  const load = useCallback(() => {
    if (!dreamer) return;
    const id = ++seq.current;
    getDreamRuns(dreamer, Date.now() / 1000 - 14 * 86_400)
      .then((data) => { if (id === seq.current) setRuns(data.runs); }, () => { if (id === seq.current) setRuns(null); });
  }, [dreamer]);
  useFocusEffect(useCallback(() => { load(); return () => { ++seq.current; }; }, [load]));
  // Quem espera outra leitura antes de reler não pode voltar à máquina que valia quando o gesto começou.
  const latest = useRef(load);
  latest.current = load;
  return { runs, reload: useCallback(() => latest.current(), []) };
}
