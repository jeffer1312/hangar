import { healthOf, peerSnap, railMachines, statusBands, type Server, type StatusGlow, type StatusHealth, type StatusSnapshot } from '@hangar/core';
import type { FeedState, StatusView } from './useStatus';
import { useMemo, useRef } from 'react';
import * as m from '@hangar/core/src/paraglide/messages';

export interface RailItem {
  id: string;
  label: string;
  local: boolean;
  /** Servidor do app correspondente a esta linha, para abrir conversas direto da máquina. */
  serverId?: string;
  /** Fora do ar ou estacionada: não é lida, aparece apagada e "não responde". */
  unreachable: boolean;
  /**
   * A leitura automática falhou sem retrato que ainda valha. É acompanhamento, não bloqueio: fica neutra, com
   * "Tentar de novo", e a falha vai ao diário.
   */
  failed: boolean;
  snap?: StatusSnapshot;
  refreshing?: boolean;
  staleRead?: boolean;
  refreshFailed?: boolean;
  bands: { mem: number[]; cpu: number[] } | null;
  /** Problemas sérios de agora, a mesma regra do ícone. */
  bad: number;
}

/** Mesma máquina, mesmo retrato e mesmo estado: a linha de antes serve. */
const sameRow = (a: RailItem, b: Omit<RailItem, 'bands' | 'bad'>) => a.id === b.id && a.label === b.label && a.local === b.local
  && a.serverId === b.serverId && a.unreachable === b.unreachable && a.failed === b.failed && a.snap === b.snap
  && a.refreshing === b.refreshing && a.staleRead === b.staleRead && a.refreshFailed === b.refreshFailed;

/** `prev`: a lista anterior; a linha que não mudou mantém o mesmo objeto, e o botão em `memo` não redesenha. */
export function railItems(local: StatusSnapshot, peers: Record<string, FeedState>, now = Date.now(), prev?: RailItem[] | null): RailItem[] | null {
  const list = railMachines(local);
  if (!list) return null;
  return list.map((mc) => {
    const unreachable = !mc.this_machine && mc.state !== 'ok';
    const snap = mc.this_machine ? local : unreachable ? undefined : peerSnap(peers[mc.id], now);
    const row = { id: mc.id, label: mc.label, local: mc.this_machine, unreachable, failed: !unreachable && !snap && !peers[mc.id]?.refreshing && !!peers[mc.id]?.failure, snap,
      refreshing: peers[mc.id]?.refreshing, staleRead: !!snap && !!peers[mc.id]?.failure,
      refreshFailed: !!snap && !!peers[mc.id]?.refreshFailed };
    const before = prev?.find((it) => it.id === mc.id);
    if (before && sameRow(before, row)) return before;
    return { ...row, bands: snap ? statusBands(snap) : null, bad: snap ? healthOf(snap).bad : 0 };
  });
}

/**
 * Trilho montado a partir dos próprios servidores conectados no app, sem depender do `peers.json` de um único servidor.
 * `primaryId` / `primaryView` é o servidor atualmente aberto via SSE; os demais vêm de `others` (leitura direta).
 */
export function serverRailItems(
  servers: readonly Server[],
  activeId: string | undefined,
  primaryId: string | undefined,
  primaryView: StatusView,
  others: Record<string, FeedState>,
  downIds: ReadonlySet<string>,
  now = Date.now(),
  prev?: RailItem[] | null,
): RailItem[] | null {
  if (servers.length < 2) return null;
  return servers.map((s) => {
    const local = s.id === activeId;
    const isPrimary = s.id === primaryId;
    let unreachable: boolean;
    let snap: StatusSnapshot | undefined;
    let failed: boolean;
    let refreshing: boolean | undefined;
    let staleRead: boolean | undefined;
    let refreshFailed: boolean | undefined;
    if (isPrimary) {
      unreachable = primaryView.kind === 'down';
      snap = primaryView.kind === 'ok' ? primaryView.snap : undefined;
      failed = primaryView.kind === 'error';
      refreshing = primaryView.kind === 'ok' ? primaryView.refreshing : undefined;
      staleRead = primaryView.kind === 'ok' ? !!primaryView.failure : undefined;
      refreshFailed = primaryView.kind === 'ok' ? !!primaryView.refreshFailed : undefined;
    } else {
      unreachable = downIds.has(s.id);
      const st = others[s.id];
      snap = unreachable ? undefined : peerSnap(st, now);
      failed = !unreachable && !snap && !st?.refreshing && !!st?.failure;
      refreshing = st?.refreshing;
      staleRead = !!snap && !!st?.failure;
      refreshFailed = !!snap && !!st?.refreshFailed;
    }
    const row = { id: s.id, label: s.label, local, serverId: s.id, unreachable, failed, snap, refreshing, staleRead, refreshFailed };
    const before = prev?.find((it) => it.id === s.id);
    if (before && sameRow(before, row)) return before;
    return { ...row, bands: snap ? statusBands(snap) : null, bad: snap ? healthOf(snap).bad : 0 };
  });
}

export function useServerRailItems(
  servers: readonly Server[],
  activeId: string | undefined,
  primaryId: string | undefined,
  primaryView: StatusView,
  others: Record<string, FeedState>,
  downIds: ReadonlySet<string>,
): RailItem[] | null {
  const prev = useRef<RailItem[] | null>(null);
  return useMemo(
    () => (prev.current = serverRailItems(servers, activeId, primaryId, primaryView, others, downIds, Date.now(), prev.current)),
    [servers, activeId, primaryId, primaryView, others, downIds],
  );
}

/** Problemas sérios das outras máquinas com retrato válido: somam ao número do ícone. */
export const remoteBad = (items: RailItem[] | null): number =>
  (items ?? []).reduce((n, it) => (it.local ? n : n + it.bad), 0);

/**
 * O ícone com as outras máquinas: o número soma os problemas sérios delas, o brilho fica vermelho com problema em
 * qualquer uma e `where` diz em quais (vazio sem problema fora daqui). Servidor fora (`down`) é o "!".
 */
export function mergedHealth(health: StatusHealth | undefined, items: RailItem[] | null, down: boolean): { badge: string | null; glow: StatusGlow | null; where: string } {
  const elsewhere = remoteBad(items);
  const bad = (health?.bad ?? 0) + elsewhere;
  const where = elsewhere > 0 && items ? items.filter((it) => it.bad > 0)
    .map((it) => (it.bad === 1 ? m.mobile_status_bad_at_one({ name: it.label }) : m.mobile_status_bad_at({ count: String(it.bad), name: it.label }))).join(', ') : '';
  return { badge: down ? '!' : bad > 0 ? String(bad) : null, glow: down || elsewhere > 0 ? 'bad' : health?.glow ?? null, where };
}
