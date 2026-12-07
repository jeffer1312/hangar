import { healthOf, statusBands, type StatusGlow, type StatusHealth, type StatusMachine, type StatusSnapshot } from '@hangar/core';
import type { StatusFailure } from './useStatus';
import * as m from '@hangar/core/src/paraglide/messages';

/** Retrato de outra máquina sem leitura boa há mais que isto deixa de valer: anéis vazios e fora do número do ícone. */
export const PEER_STALE_MS = 90_000;

/** O último retrato bom de outra máquina (`at`, a hora dele) e a falha da última leitura, se falhou. */
export type PeerState = { snap?: StatusSnapshot; at?: number; failure?: StatusFailure };

export const peerSnap = (p: PeerState | undefined, now: number): StatusSnapshot | undefined =>
  p?.snap && now - (p.at ?? 0) <= PEER_STALE_MS ? p.snap : undefined;

/** As máquinas do retrato local sem os aparelhos (`app:`); com uma só, nada: o painel fica como sem a lista. */
export function railMachines(snap: StatusSnapshot | undefined): StatusMachine[] | null {
  const list = (snap?.machines ?? []).filter((mc) => !mc.id.startsWith('app:'));
  return list.length >= 2 ? list : null;
}

/** Outras máquinas que o bloco local diz estarem de pé: só elas são lidas. */
export const peerIds = (machines: StatusMachine[] | undefined): string[] =>
  (machines ?? []).filter((mc) => !mc.id.startsWith('app:') && !mc.this_machine && mc.state === 'ok').map((mc) => mc.id);

export interface RailItem {
  id: string;
  label: string;
  local: boolean;
  /** Fora no bloco local: não é lida. */
  down: boolean;
  /** Fora, ou a leitura falhou sem retrato que ainda valha. */
  unreachable: boolean;
  snap?: StatusSnapshot;
  bands: { mem: number[]; cpu: number[] } | null;
  /** Problemas sérios de agora, a mesma regra do ícone. */
  bad: number;
}

export function railItems(local: StatusSnapshot, peers: Record<string, PeerState>, now = Date.now()): RailItem[] | null {
  const list = railMachines(local);
  if (!list) return null;
  return list.map((mc) => {
    const down = !mc.this_machine && mc.state !== 'ok';
    const snap = mc.this_machine ? local : down ? undefined : peerSnap(peers[mc.id], now);
    return {
      id: mc.id, label: mc.label, local: mc.this_machine, down,
      unreachable: down || (!snap && !!peers[mc.id]?.failure),
      snap, bands: snap ? statusBands(snap) : null, bad: snap ? healthOf(snap).bad : 0,
    };
  });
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
