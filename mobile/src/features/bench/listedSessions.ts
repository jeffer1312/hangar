import { isSubagent, type AggSession, type ServerBucket, type SessionInfo } from '@hangar/core';

// A sessão que a bancada abre e o subagente ficam no store, para a conversa abrir pela página da Bancada e por quem o
// chamou, e fora do que lista, busca ou conta sessões.
const listed = new WeakMap<readonly AggSession[], AggSession[]>();
const withoutSubagents = new WeakMap<AggSession, { key: string; row: AggSession }>();

// O subagente entra no grupo de quem o abriu: sem tirá-lo dos pares, a linha diria um grupo com quem não está na lista.
function dropPeers(row: AggSession, gone: ReadonlySet<string>): AggSession {
  const peers = row.pair_peers?.filter((p) => !gone.has(`${row.serverId}::${p}`)) ?? [];
  if (peers.length === (row.pair_peers?.length ?? 0)) return row;
  const key = peers.join('\n');
  const known = withoutSubagents.get(row);
  if (known?.key === key) return known.row;
  const next: AggSession = peers.length ? { ...row, pair_peers: peers }
    : { ...row, pair_peers: null, pair_gid: null, pair_task: null, pair_owner: null, pair_lead: null, pair_tag: null };
  withoutSubagents.set(row, { key, row: next });
  return next;
}

/** Da bancada ou subagente: fora do que lista, busca ou conta sessões. */
export const isUnlisted = (row: SessionInfo) => !!row.bench_env || isSubagent(row);

/** Memoizado: serve dentro de um seletor do store. Sem sessão da bancada nem subagente, devolve a própria lista. */
export function listedRows<T extends AggSession[] | undefined>(rows: T): T {
  if (!rows) return rows;
  let out = listed.get(rows);
  if (!out) {
    out = rows.some(isUnlisted) ? rows.filter((r) => !isUnlisted(r)) : rows;
    const gone = new Set(rows.filter(isSubagent).map((r) => `${r.serverId}::${r.name}`));
    if (gone.size) out = out.map((r) => dropPeers(r, gone));
    listed.set(rows, out);
  }
  return out as T;
}

// O que a última linha de cada sessão disse: na queda do servidor as linhas somem, e trocar a tela de quem está
// escrevendo numa sessão comum perderia o texto.
const lastSeen = new Map<string, boolean>();

/** Conversa da bancada só se acompanha: o que muda a sessão ou a pasta dela mudaria a medida. Sem uma lista boa do
 *  servidor vale a última linha vista; sem nenhuma não dá para saber, e vale como da bancada. Máquina que saiu da
 *  lista não tem sessão que se possa mudar. */
export function isBenchSession({ rows, byServer }: { rows: readonly AggSession[]; byServer?: readonly ServerBucket[] }, serverId: string, name: string) {
  const row = rows.find((r) => r.serverId === serverId && r.name === name);
  const key = `${serverId}::${name}`;
  if (row) {
    lastSeen.set(key, !!row.bench_env);
    return !!row.bench_env;
  }
  const unknown = !!byServer?.some((b) => b.server.id === serverId && (!b.loaded || !!b.error));
  return unknown && (lastSeen.get(key) ?? true);
}
