// Subagente: filha ligada fora da lista de sessões, vista de dentro da conversa de quem a abriu.
import { hangarToolName } from './toolSheet';
import type { ChatEvent, SessionInfo } from './types';

/** Fora de toda lista de sessões. Sem pai ela volta: o servidor só manda `subagent` com `linked_by`. */
export function isSubagent(row: Pick<SessionInfo, 'subagent' | 'linked_by'>): boolean {
  return row.subagent === true && !!row.linked_by;
}

export interface SubagentCall {
  /** `id` do evento da chamada: o lugar da linha na conversa. */
  eventId: string;
  name: string;
  provider: string | null;
  model: string | null;
  account: string | null;
  ts: number | null;
  /** A chamada já voltou: sem linha na lista, o subagente fechou; antes disso, ainda abre. */
  opened: boolean;
}

const text = (value: unknown): string | null => (typeof value === 'string' && value.trim() ? value.trim() : null);

/** O nome com que a sessão de fato abriu: o servidor troca o pedido quando ele já existe. */
function openedName(result: string | null | undefined): string | null {
  const found = /"name"\s*:\s*"((?:[^"\\]|\\.)*)"/.exec(result ?? '');
  if (!found) return null;
  try { return text(JSON.parse(`"${found[1]}"`)); } catch { return null; }
}

/** Os subagentes abertos na conversa, na ordem; a chamada recusada não conta. */
export function subagentCalls(events: readonly ChatEvent[]): SubagentCall[] {
  const results = new Map<string, ChatEvent>();
  for (const ev of events) if (ev.kind === 'tool_result' && ev.tool_use_id) results.set(ev.tool_use_id, ev);
  const out: SubagentCall[] = [];
  for (const ev of events) {
    if (ev.kind !== 'tool_use' || hangarToolName(ev.tool_name ?? '') !== 'new_session') continue;
    const input = (ev.tool_input ?? {}) as Record<string, unknown>;
    const asked = text(input.nome);
    if (input.subagent !== true || !asked) continue;
    const result = ev.tool_use_id ? results.get(ev.tool_use_id) : undefined;
    if (result?.is_error) continue;
    out.push({
      eventId: ev.id,
      name: openedName(typeof result?.result === 'string' ? result.result : result?.text) ?? asked,
      provider: text(input.provider), model: text(input.model), account: text(input.conta) ?? text(input.codex_account), ts: ev.ts ?? null,
      opened: !!result,
    });
  }
  return out;
}

/** O que a linha diz do trabalho: a descrição da sessão, senão o nome sem os hífens. */
export function subagentTitle(name: string, row?: Pick<SessionInfo, 'description' | 'description_suggestion'> | null): string {
  const said = row?.description?.trim() || row?.description_suggestion?.trim();
  if (said) return said;
  const words = name.replace(/[-_]+/g, ' ').trim();
  return words ? words[0].toUpperCase() + words.slice(1) : name;
}

// A linha que o servidor põe no começo do primeiro pedido (`crates/hangar-delegation/src/guidance.rs`).
const CHILD_LINE = /^Você é filha ligada de '[^]*?': sua resposta final volta sozinha ao pai;[^]*?que chega ao pai\.(?: Turno que só registra espera [^]*?a entrega vai sem o marcador\.)?\s*/;

/** O pedido que abriu a sessão, sem a linha de instruções da filha; null em mensagem que não a traz. */
export function childRequest(message: string): string | null {
  const line = CHILD_LINE.exec(message)?.[0];
  return line ? message.slice(line.length) : null;
}
