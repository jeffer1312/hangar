// Marcadores, filtro O(1) e API do Beta "Nova coordenação" compartilhados entre clientes.
import { apiFetchForServer } from './api';
import { isMissingRoute } from './pluginUi';
import type { Server } from './servers';
import type { ChatEvent } from './types';
import { parseCanal } from './format';

export const CHILD_CHANNEL = 'filha';
export const INTERNAL_PREFIX = '[coord-interno]';

export interface CoordinationBetaConfig {
  enabled: boolean;
}

function parseBetaConfig(data: unknown): CoordinationBetaConfig {
  if (!data || typeof data !== 'object' || typeof (data as Record<string, unknown>).enabled !== 'boolean') {
    throw new Error('coordination_beta_invalid_payload');
  }
  return { enabled: (data as CoordinationBetaConfig).enabled };
}

export async function getCoordinationBeta(server: Server): Promise<CoordinationBetaConfig> {
  try {
    const data = await apiFetchForServer<unknown>(server, '/api/coordination/beta');
    return parseBetaConfig(data);
  } catch (err) {
    if (isMissingRoute(err)) return { enabled: false };
    throw err;
  }
}

export async function saveCoordinationBeta(server: Server, enabled: boolean): Promise<CoordinationBetaConfig> {
  const data = await apiFetchForServer<unknown>(server, '/api/coordination/beta', {
    method: 'PUT',
    body: JSON.stringify({ enabled }),
  });
  return parseBetaConfig(data);
}

/** `true` quando a resposta do assistente começa com o marcador interno da coordenadora. */
export function isInternalCoordReply(text: string): boolean {
  return text.trimStart().startsWith(INTERNAL_PREFIX);
}

/** Remove `[coord-interno]` do começo para exibição limpa no painel flutuante. */
export function stripInternalCoordPrefix(text: string): string {
  const trimmed = text.trimStart();
  if (!trimmed.startsWith(INTERNAL_PREFIX)) return text;
  return trimmed.slice(INTERNAL_PREFIX.length).replace(/^[\s:\-—–]+/, '');
}

/** Segura decisão na prévia ao vivo enquanto só chegou espaço inicial ou prefixo incompleto de `[coord-interno]`. */
export function needsCoordPrefixBuffer(text: string): boolean {
  const trimmed = text.trimStart();
  if (trimmed.length === 0) {
    return text.length > 0 && text.length < 32;
  }
  return trimmed.startsWith('[')
    && trimmed.length < INTERNAL_PREFIX.length
    && INTERNAL_PREFIX.startsWith(trimmed);
}

function stripCoordMetadata(body: string): string {
  let out = body;
  for (const marker of ['\n\n[regras de coordenação]', '\n\n[coord: ', '\n[coord: ']) {
    const idx = out.indexOf(marker);
    if (idx !== -1) out = out.slice(0, idx);
  }
  return out.trim();
}

/** Detecta `[de: <filha>] [filha] ...` (canal 1:1 de filha ligada). */
export function parseChildPeerMessage(text: string): { sender: string; body: string } | null {
  const trimmed = text.trimStart();
  if (!trimmed.startsWith('[de: ')) return null;
  const close = trimmed.indexOf(']');
  if (close < 6) return null;
  const sender = trimmed.slice(5, close).trim();
  if (!sender) return null;
  const rest = trimmed.slice(close + 1).trimStart();
  const parsed = parseCanal(rest);
  if (!parsed || parsed.canal !== CHILD_CHANNEL) return null;
  return { sender, body: stripCoordMetadata(parsed.text) };
}

/** Decisão O(1) local por evento: só oculta `[de: ...] [filha]` e resposta `[coord-interno]`. */
export function isHiddenCoordinationEvent(ev: Pick<ChatEvent, 'kind' | 'text'>): boolean {
  if (ev.kind === 'user_msg' && typeof ev.text === 'string') {
    return parseChildPeerMessage(ev.text) !== null;
  }
  if (ev.kind === 'assistant_msg' && typeof ev.text === 'string') {
    return isInternalCoordReply(ev.text);
  }
  return false;
}

export type CoordinationFeedKind = 'from_child' | 'to_child' | 'internal';
export type CoordinationOutboundKind = 'new_session' | 'send' | 'child_answer';

export interface CoordinationFeedItem {
  id: string;
  kind: CoordinationFeedKind;
  outboundKind?: CoordinationOutboundKind;
  /** Nome da filha ligada (ausente em notas internas sem destinatário específico). */
  child?: string;
  text: string;
  ts?: number | null;
  /** Indica alerta de pergunta ou erro estrutural vindo da filha. */
  alert?: 'question' | 'error';
}

function classifyChildAlert(body: string): 'question' | 'error' | undefined {
  const lower = body.toLowerCase();
  if (lower.includes('pergunta (interaction_id') || lower.includes('está esperando resposta')) return 'question';
  if (lower.includes('não voltou sozinha') || lower.includes('não pôde ser conferida')) return 'error';
  return undefined;
}

function pickString(input: Record<string, unknown>, keys: readonly string[]): string {
  for (const key of keys) {
    const val = input[key];
    if (typeof val === 'string' && val.trim().length > 0) return val.trim();
  }
  return '';
}

function summarizeAnswers(raw: unknown): string {
  if (!Array.isArray(raw)) return '';
  const parts: string[] = [];
  for (const item of raw) {
    if (typeof item === 'string' && item.trim().length > 0) {
      parts.push(item.trim());
      continue;
    }
    if (item && typeof item === 'object') {
      const obj = item as Record<string, unknown>;
      if (typeof obj.value === 'string' && obj.value.trim().length > 0) {
        parts.push(obj.value.trim());
      } else if (Array.isArray(obj.labels)) {
        const labels = obj.labels.filter((l): l is string => typeof l === 'string' && l.trim().length > 0);
        if (labels.length > 0) parts.push(labels.join(', '));
      } else if (typeof obj.label === 'string' && obj.label.trim().length > 0) {
        parts.push(obj.label.trim());
      }
    }
  }
  return parts.join(' · ');
}

function extractOutboundChildCall(
  ev: ChatEvent,
): { child: string; text: string; outboundKind: CoordinationOutboundKind } | null {
  if (ev.kind !== 'tool_use') return null;
  const tool = (ev.tool_name ?? '').toLowerCase();
  const short = tool.includes('__') ? tool.slice(tool.lastIndexOf('__') + 2) : tool;
  if (short !== 'send' && short !== 'new_session' && short !== 'child_answer') return null;
  if (!ev.tool_input || typeof ev.tool_input !== 'object') return null;
  const input = ev.tool_input as Record<string, unknown>;
  const rawChild = pickString(input, ['alvo', 'nome', 'session', 'name', 'sessao', 'child', 'filha']);
  if (!rawChild) return null;
  const machine = short === 'new_session' && !rawChild.includes('::') ? pickString(input, ['machine']) : '';
  const child = machine ? `${machine}::${rawChild}` : rawChild;
  const text = pickString(input, ['texto', 'initial_prompt', 'message', 'text', 'prompt', 'answer', 'resposta'])
    || summarizeAnswers(input.answers);
  if (!text) return null;
  return { child, text, outboundKind: short };
}

/**
 * Monta o feed bilateral do painel flutuante de coordenação a partir dos eventos brutos em duas passadas,
 * preservando os envios iniciais (`new_session`/`send`) mesmo para filhas já encerradas.
 */
export function buildCoordinationFeed(
  events: readonly ChatEvent[],
  knownChildren: ReadonlySet<string>,
): { items: CoordinationFeedItem[]; hiddenCount: number } {
  const childNames = new Set(knownChildren);

  // Passada 1: descobrir todas as filhas do histórico antes de filtrar chamadas de saída.
  for (let i = 0; i < events.length; i += 1) {
    const ev = events[i];
    if (ev.kind === 'user_msg' && typeof ev.text === 'string') {
      const parsed = parseChildPeerMessage(ev.text);
      if (parsed) childNames.add(parsed.sender);
      continue;
    }
    const outbound = extractOutboundChildCall(ev);
    if (outbound && outbound.outboundKind === 'child_answer') {
      childNames.add(outbound.child);
    }
  }

  // Passada 2: construir a linha do tempo cronológica completa.
  const items: CoordinationFeedItem[] = [];
  let hiddenCount = 0;

  for (let i = 0; i < events.length; i += 1) {
    const ev = events[i];
    if (ev.kind === 'user_msg' && typeof ev.text === 'string') {
      const parsed = parseChildPeerMessage(ev.text);
      if (parsed) {
        hiddenCount += 1;
        items.push({
          id: `in-${ev.id || i}`,
          kind: 'from_child',
          child: parsed.sender,
          text: parsed.body,
          ts: ev.ts,
          alert: classifyChildAlert(parsed.body),
        });
      }
      continue;
    }
    if (ev.kind === 'assistant_msg' && typeof ev.text === 'string' && isInternalCoordReply(ev.text)) {
      hiddenCount += 1;
      items.push({
        id: `note-${ev.id || i}`,
        kind: 'internal',
        text: stripInternalCoordPrefix(ev.text),
        ts: ev.ts,
      });
      continue;
    }
    const outbound = extractOutboundChildCall(ev);
    if (outbound && childNames.has(outbound.child)) {
      items.push({
        id: `out-${ev.id || i}`,
        kind: 'to_child',
        outboundKind: outbound.outboundKind,
        child: outbound.child,
        text: outbound.text,
        ts: ev.ts,
      });
    }
  }
  return { items, hiddenCount };
}
