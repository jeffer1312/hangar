// Quadro `sessions` da lista ao vivo: a lista inteira ou, para quem anunciou `list_delta=1`, o que mudou desde o último
// retrato que esta conexão recebeu. O par no servidor é o `crates/hangar-session-base/src/list/session_list.rs`.
import type { SessionInfo } from './types';

/** A lista que o app tem. `seq` nulo: servidor antigo, que só manda a lista inteira. */
export interface ListSnapshot { seq: string | null; rows: SessionInfo[] }

/** A lista depois do quadro, com o mesmo objeto na linha que ele não cita. `null`: a diferença é sobre um retrato que o
 *  app não tem, e só a lista inteira conserta. Quadro torto lança. */
export function applyListFrame(data: string, current: ListSnapshot | null): ListSnapshot | null {
  const frame: unknown = JSON.parse(data);
  if (Array.isArray(frame)) return { seq: null, rows: frame as SessionInfo[] };
  const { base, seq, rows, removed, order } = (frame ?? {}) as Record<string, unknown>;
  if (typeof seq !== 'string' || !Array.isArray(rows)) throw new Error('invalid_sessions');
  if (base === undefined) return { seq, rows: rows as SessionInfo[] };
  if (typeof base !== 'string' || !Array.isArray(removed)) throw new Error('invalid_sessions');
  if (!current || current.seq !== base) return null;
  // O Map guarda a ordem: a linha trocada fica no lugar e a nova entra no fim, como o servidor conta.
  const byName = new Map<string, SessionInfo>(current.rows.map((row) => [row.name, row]));
  for (const name of removed as string[]) byName.delete(name);
  for (const row of rows as SessionInfo[]) byName.set(row.name, row);
  if (!Array.isArray(order)) return { seq, rows: [...byName.values()] };
  const ordered = (order as string[]).flatMap((name) => byName.get(name) ?? []);
  return ordered.length === byName.size ? { seq, rows: ordered } : null;
}
