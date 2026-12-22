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
