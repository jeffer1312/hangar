import type { AggSession, ServerBucket } from '@hangar/core';

// A sessão que a bancada abre fica no store, para a conversa abrir pela página da Bancada, e fora do que lista,
// busca ou conta sessões.
const listed = new WeakMap<readonly AggSession[], AggSession[]>();

/** Memoizado: serve dentro de um seletor do store. Sem sessão da bancada, devolve a própria lista. */
export function listedRows<T extends AggSession[] | undefined>(rows: T): T {
  if (!rows) return rows;
  let out = listed.get(rows);
  if (!out) {
    out = rows.some((r) => r.bench_env) ? rows.filter((r) => !r.bench_env) : rows;
    listed.set(rows, out);
  }
  return out as T;
}

/** Conversa da bancada só se acompanha: o que muda a sessão ou a pasta dela mudaria a medida. Sem a linha e sem
 *  uma lista boa do servidor (a primeira, ou a da volta de uma queda) não dá para saber, e vale como da bancada. */
export function isBenchSession({ rows, byServer }: { rows: readonly AggSession[]; byServer?: readonly ServerBucket[] }, serverId: string, name: string) {
  const row = rows.find((r) => r.serverId === serverId && r.name === name);
  return row ? !!row.bench_env : !!byServer?.some((b) => b.server.id === serverId && (!b.loaded || !!b.error));
}
