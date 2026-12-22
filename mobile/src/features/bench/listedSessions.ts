import type { AggSession } from '@hangar/core';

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

/** Conversa da bancada só se acompanha: o que muda a sessão ou a pasta dela mudaria a medida. */
export const isBenchSession = (rows: readonly AggSession[], serverId: string, name: string) =>
  !!rows.find((r) => r.serverId === serverId && r.name === name)?.bench_env;
