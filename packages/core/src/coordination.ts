// Marcadores, filtro O(1) e API do Beta "Nova coordenação" compartilhados entre clientes.
import { apiFetchForServer } from './api';
import { isMissingRoute } from './pluginUi';
import type { Server } from './servers';
import type { ChatEvent } from './types';
import { isAgentSpeech, isProgressUpdate } from './agentSpeech';
import { parseCanal, parsePeerMessage } from './format';
import { hangarToolName } from './toolSheet';
import * as m from './paraglide/messages';

export const CHILD_CHANNEL = 'filha';
export const CHILD_DIRECT_CHANNEL = 'filha-recado';
/** Relato de um subagente do próprio agente (Antigravity, equipe do Claude). */
export const SUBAGENT_CHANNEL = 'subagente';
export const INTERNAL_PREFIX = '[coord-interno]';
export const UPDATE_PREFIX = '[coord-update]';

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

/** `true` quando a resposta do assistente é um boletim periódico de andamento da coordenadora. */
export function isUpdateCoordReply(text: string): boolean {
  return text.trimStart().startsWith(UPDATE_PREFIX);
}

/** `true` quando a resposta pertence apenas ao painel de coordenação (`[coord-interno]` ou `[coord-update]`). */
export function isCoordOnlyReply(text: string): boolean {
  return isInternalCoordReply(text) || isUpdateCoordReply(text);
}

function stripPrefix(text: string, prefix: string): string {
  const trimmed = text.trimStart();
  if (!trimmed.startsWith(prefix)) return text;
  let rest = trimmed.slice(prefix.length);
  // Remove separadores horizontais na mesma linha após o prefixo; preserva `-` em números negativos ou flags (`-5%`, `--foo`).
  for (;;) {
    rest = rest.replace(/^[ \t]+/, '');
    if (rest.startsWith(':') || rest.startsWith('—') || rest.startsWith('–')) {
      rest = rest.slice(1);
      continue;
    }
    if (rest.startsWith('-') && (rest.length === 1 || /^[ \t\r\n]/.test(rest[1]))) {
      rest = rest.slice(1);
      continue;
    }
    break;
  }
  return rest.replace(/^[\r\n]+/, '');
}

/** Remove `[coord-interno]` do começo para exibição limpa no painel flutuante. */
export function stripInternalCoordPrefix(text: string): string {
  return stripPrefix(text, INTERNAL_PREFIX);
}

/** Remove `[coord-update]` do começo para exibição limpa na aba Atualizações. */
export function stripUpdateCoordPrefix(text: string): string {
  return stripPrefix(text, UPDATE_PREFIX);
}

/** Remove `[coord-interno]` ou `[coord-update]` do começo da resposta. */
export function stripCoordReplyPrefix(text: string): string {
  if (isInternalCoordReply(text)) return stripInternalCoordPrefix(text);
  if (isUpdateCoordReply(text)) return stripUpdateCoordPrefix(text);
  return text;
}

/** Segura decisão na prévia ao vivo enquanto só chegou espaço inicial ou prefixo incompleto de `[coord-interno]`/`[coord-update]`. */
export function needsCoordPrefixBuffer(text: string): boolean {
  const trimmed = text.trimStart();
  if (trimmed.length === 0) {
    return text.length > 0 && text.length < 32;
  }
  if (!trimmed.startsWith('[')) return false;
  return (
    (trimmed.length < INTERNAL_PREFIX.length && INTERNAL_PREFIX.startsWith(trimmed))
    || (trimmed.length < UPDATE_PREFIX.length && UPDATE_PREFIX.startsWith(trimmed))
  );
}

function stripCoordMetadata(body: string): string {
  let out = body;
  for (const marker of ['\n\n[regras de coordenação]', '\n\n[coord: ', '\n[coord: ']) {
    const idx = out.indexOf(marker);
    if (idx !== -1) out = out.slice(0, idx);
  }
  return out.trim();
}

export interface ParsedChildPeerMessage {
  sender: string;
  body: string;
  direct: boolean;
}

/**
 * Detecta mensagens 1:1 de filha ligada:
 * - `[de: <filha>] [filha] ...` (retorno automático: `direct = false`)
 * - `[de: <filha>] [filha-recado] ...` (recado direto via `send`: `direct = true`)
 * - `[de: <filha>] ...` sem etiqueta quando `<filha>` está em `knownChildren` (`direct = true`)
 */
export function parseChildPeerMessage(
  text: string,
  knownChildren?: ReadonlySet<string>,
): ParsedChildPeerMessage | null {
  const trimmed = text.trimStart();
  if (!trimmed.startsWith('[de: ')) return null;
  const close = trimmed.indexOf(']');
  if (close < 6) return null;
  const sender = trimmed.slice(5, close).trim();
  if (!sender) return null;
  const rest = trimmed.slice(close + 1).trimStart();
  const parsed = parseCanal(rest);
  if (parsed) {
    if (parsed.canal === CHILD_CHANNEL) {
      return { sender, body: stripCoordMetadata(parsed.text), direct: false };
    }
    if (parsed.canal === CHILD_DIRECT_CHANNEL) {
      return { sender, body: stripCoordMetadata(parsed.text), direct: true };
    }
    return null;
  }
  if (knownChildren?.has(sender)) {
    return { sender, body: stripCoordMetadata(rest), direct: true };
  }
  return null;
}

export type CoordinationPeer =
  | { kind: 'notice'; source: string; body: string }
  | ({ kind: 'child' } & ParsedChildPeerMessage);

/** Corpo do recado sem a etiqueta de subagente, para a bolha que só mostra o remetente. */
export function withoutSubagentTag(text: string): string {
  const channel = parseCanal(text);
  return channel?.canal === SUBAGENT_CHANNEL ? channel.text : text;
}

/** O relato que o Codex grava como mensagem de usuário; corpo que não é texto vai como JSON. */
function parseCodexSubagent(text: string): { name: string; body: string } | null {
  const inner = text.trim().match(/^<subagent_notification>([\s\S]*)<\/subagent_notification>$/)?.[1];
  if (!inner) return null;
  try {
    const { agent_path: path, status } = JSON.parse(inner) as { agent_path?: unknown; status?: unknown };
    if (!status || typeof status !== 'object') return null;
    const [outcome, report] = (Object.entries(status)[0] ?? []) as [string?, unknown?];
    if (report === undefined) return null;
    const name = typeof path === 'string' ? [...(path.split('/').pop() ?? '')].slice(0, 24).join('') : '';
    // O aviso não tem a cor do cartão: a falha vai escrita.
    const failed = outcome === 'errored' || outcome === 'failed' ? `${m.subagente_card_falhou()}\n\n` : '';
    return { name: name || 'Codex', body: failed + (typeof report === 'string' ? report : `\`\`\`json\n${JSON.stringify(report, null, 2)}\n\`\`\``) };
  } catch {
    return null;
  }
}

/**
 * O recado que mora no painel de coordenação, e não na conversa: aviso automático (`[painel: …]`, plugin), relato de
 * subagente (Antigravity, equipe do Claude, Codex), mensagem de filha ou marco `[grupo: <filha conhecida>]`. O filtro e o painel decidem por aqui: o que some de um aparece no outro.
 */
export function classifyCoordinationPeer(text: string, knownChildren?: ReadonlySet<string>): CoordinationPeer | null {
  const child = parseChildPeerMessage(text, knownChildren);
  if (child) return { kind: 'child', ...child };
  const codex = parseCodexSubagent(text);
  if (codex) return { kind: 'notice', source: `${SUBAGENT_CHANNEL} ${codex.name}`, body: codex.body.trim() };
  const msg = parsePeerMessage(text);
  if (!msg) return null;
  const channel = parseCanal(msg.text);
  const body = channel?.text ?? msg.text;
  if (msg.scope === 'peer' && channel?.canal === SUBAGENT_CHANNEL) {
    return { kind: 'notice', source: `${SUBAGENT_CHANNEL} ${msg.from}`, body: body.trim() };
  }
  if (msg.scope === 'panel') return { kind: 'notice', source: msg.from, body: body.trim() };
  if (msg.scope === 'group' && knownChildren?.has(msg.from)) {
    return { kind: 'child', sender: msg.from, body: stripCoordMetadata(body), direct: true };
  }
  return null;
}

/** Decisão O(1) local por evento: oculta avisos automáticos, marcos de grupo de filha conhecida, mensagens de filha (`[filha]`, `[filha-recado]` ou filha conhecida) e `[coord-interno]`/`[coord-update]`. */
export function isHiddenCoordinationEvent(
  ev: Pick<ChatEvent, 'kind' | 'text' | 'progress_update'>,
  knownChildren?: ReadonlySet<string>,
): boolean {
  if (ev.kind === 'user_msg' && typeof ev.text === 'string') {
    return isStopCheck(ev.text) || classifyCoordinationPeer(ev.text, knownChildren) !== null;
  }
  if (isAgentSpeech(ev) && typeof ev.text === 'string') {
    return isCoordOnlyReply(ev.text);
  }
  return false;
}

/** Pergunta ao dono, pelo nome que cada agente usa. */
const QUESTION_TOOLS = new Set(['AskUserQuestion', 'ExitPlanMode', 'request_user_input', 'question', 'ask']);
const OWNER_HANGAR_TOOLS = new Set(['notify_owner', 'html_render', 'request_secret', 'connect_assistant']);

/** Pergunta ou plano posto diante da pessoa: a resposta dela volta como resultado da chamada, e não como mensagem. */
export const asksOwner = (ev: ChatEvent) => ev.kind === 'tool_use' && (QUESTION_TOOLS.has(ev.tool_name ?? '') || ev.tool_name === 'ask_question');

/** Resumo da página antiga com alguma chamada dentro; o que só tem raciocínio não separa as falas. */
function summarizesCalls({ kind, work: w }: ChatEvent): boolean {
  return kind === 'work' && !!w && w.read + w.searched + w.edited + w.created + w.ran + w.other > 0;
}

export interface MidTurn {
  /** Falas do meio de turnos automáticos: vão para o painel, como o `[coord-interno]`. */
  texts: ReadonlySet<ChatEvent>;
  /** O turno em curso foi aberto por filha, vigia ou plugin. */
  automatic: boolean;
}

/**
 * Texto que o agente escreve no meio de um turno aberto por filha, vigia ou plugin. A última fala do turno fica na conversa
 * quando não tem marcador, porque pode ser para o dono; com o turno em curso (`running`) ela espera no painel. O recado que
 * chega sem o agente ter fechado o turno anterior entrou no meio dele, que continua sendo do dono. As mesmas regras do `MidTurn`
 * do desktop.
 */
export function midTurn(events: readonly ChatEvent[], knownChildren: ReadonlySet<string>, running: boolean): MidTurn {
  const texts = new Set<ChatEvent>();
  let automatic = false;
  let closed = false;
  // Falas que ainda podem ser a última do turno, com quantas delas já têm outra chamada depois.
  let open: ChatEvent[] = [];
  let followed = 0;
  const release = () => { open = []; followed = 0; };
  for (const ev of events) {
    if (ev.kind === 'user_msg') {
      if (ev.id.startsWith('queued-')) continue;
      const notice = classifyCoordinationPeer(ev.text ?? '', knownChildren) !== null;
      // Outro recado no meio do turno automático não o fecha: as falas dele continuam à espera.
      const sameTurn = notice && automatic && !closed;
      automatic = notice && (automatic || closed);
      closed = false;
      if (!sameTurn) release();
    } else if (ev.kind === 'tool_use' || summarizesCalls(ev)) {
      const name = ev.tool_name ?? '';
      closed = false;
      followed = open.length;
      // A resposta do dono a uma pergunta continua o mesmo turno, que passa a ser dele.
      if (QUESTION_TOOLS.has(name)) automatic = false;
      // O texto antes destas é o contexto que o dono lê.
      if (QUESTION_TOOLS.has(name) || OWNER_HANGAR_TOOLS.has(hangarToolName(name) ?? '')) release();
      // O aviso da CLI e a saída de um comando local do dono também chegam como fala.
    } else if (isAgentSpeech(ev) && ev.notice_meta == null && !ev.id.startsWith('local-') && ev.text?.trim()) {
      // Frase de andamento nunca fecha o turno.
      if (!isProgressUpdate(ev)) closed = true;
      for (const said of open.splice(0, followed)) texts.add(said);
      followed = 0;
      if (automatic && !isCoordOnlyReply(ev.text) && !ev.tool_input && !ev.orq && !ev.image_count && !ev.is_error) open.push(ev);
    }
  }
  if (running) for (const said of open) texts.add(said);
  return { texts, automatic };
}

/** Conferência automática da parada: o servidor a manda à sessão, e o dono não tem o que fazer com ela. */
function isStopCheck(text: string): boolean {
  const peer = parsePeerMessage(text.trimStart());
  return peer?.scope === 'panel' && peer.from === 'parada';
}

/** A antiga conferência automática, ainda nas conversas gravadas, e a resposta `[coord-interno]` ficam ocultas mesmo sem a Nova coordenação. */
export function isHiddenInternalMessage(ev: Pick<ChatEvent, 'kind' | 'text' | 'progress_update'>): boolean {
  if (typeof ev.text !== 'string') return false;
  return ev.kind === 'user_msg' ? isStopCheck(ev.text) : isAgentSpeech(ev) && isInternalCoordReply(ev.text);
}

/** Filhas ligadas locais e remotas (`<servidor>::<pai>`) na lista de sessões agregadas. */
export function linkedChildrenForParent<T extends { name: string; linked_by?: string | null; serverId?: string }>(
  rows: readonly T[],
  parent: { serverId?: string; serverIdent?: string | null; name: string },
  identByServer?: ReadonlyMap<string, string>,
): Array<{ displayName: string; row: T }> {
  const out: Array<{ displayName: string; row: T }> = [];
  const remoteSuffix = `::${parent.name}`;
  for (let i = 0; i < rows.length; i += 1) {
    const r = rows[i];
    const lb = r.linked_by;
    if (!lb) continue;
    if (
      lb === parent.name
      && (parent.serverId === undefined || r.serverId === undefined || r.serverId === parent.serverId)
    ) {
      out.push({ displayName: r.name, row: r });
      continue;
    }
    if (
      parent.serverId !== undefined
      && r.serverId !== undefined
      && r.serverId !== parent.serverId
      && lb.endsWith(remoteSuffix)
    ) {
      const prefix = lb.slice(0, lb.length - remoteSuffix.length);
      if (prefix === parent.serverId || (parent.serverIdent && prefix === parent.serverIdent)) {
        const machine = identByServer?.get(r.serverId) || r.serverId;
        out.push({ displayName: `${machine}::${r.name}`, row: r });
      }
    }
  }
  out.sort((a, b) => a.displayName.localeCompare(b.displayName));
  return out;
}

/** Nome antigo → novo das sessões que esta conversa renomeou (`session_rename`); a troca recusada não conta. */
function childRenames(events: readonly Pick<ChatEvent, 'kind' | 'tool_name' | 'tool_input' | 'tool_use_id' | 'is_error'>[]): Map<string, string> {
  const asked = new Map<string, [string, string]>();
  const out = new Map<string, string>();
  for (const ev of events) {
    if (!ev.tool_use_id) continue;
    if (ev.kind === 'tool_use' && hangarToolName(ev.tool_name) === 'session_rename') {
      const input = (ev.tool_input ?? {}) as Record<string, unknown>;
      // Só renomeia na própria máquina: o prefixo dela não faz parte do nome da filha.
      const from = pickString(input, ['alvo']).split('::').pop() ?? '';
      const to = pickString(input, ['new_name']);
      if (from && to && from !== to) asked.set(ev.tool_use_id, [from, to]);
    } else if (ev.kind === 'tool_result' && !ev.is_error) {
      const done = asked.get(ev.tool_use_id);
      if (!done) continue;
      out.set(...done);
      out.delete(done[1]);
    }
  }
  return out;
}

/** Coleta nomes de filhas já identificadas no histórico somados às filhas vivas conhecidas. */
export function collectKnownCoordinationChildren(
  events: readonly Pick<ChatEvent, 'kind' | 'text' | 'tool_name' | 'tool_input' | 'tool_use_id' | 'result' | 'is_error'>[],
  liveChildren: ReadonlySet<string>,
  renamed: ReadonlyMap<string, string> = childRenames(events),
): Set<string> {
  const names = new Set(liveChildren);
  const resultsById = new Map<string, Pick<ChatEvent, 'result' | 'text' | 'is_error'>>();
  for (let i = 0; i < events.length; i += 1) {
    const ev = events[i];
    if (ev.kind === 'tool_result' && typeof ev.tool_use_id === 'string' && ev.tool_use_id.trim()) {
      resultsById.set(ev.tool_use_id.trim(), ev);
    }
  }
  for (let i = 0; i < events.length; i += 1) {
    const ev = events[i];
    if (ev.kind === 'user_msg' && typeof ev.text === 'string') {
      const parsed = parseChildPeerMessage(ev.text);
      if (parsed) names.add(parsed.sender);
      continue;
    }
    const outbound = extractOutboundChildCall(ev);
    if (outbound && outbound.outboundKind === 'child_answer') {
      const id = typeof ev.tool_use_id === 'string' ? ev.tool_use_id.trim() : '';
      const res = id ? resultsById.get(id) : undefined;
      const resText = typeof res?.result === 'string' ? res.result : (typeof res?.text === 'string' ? res.text : '');
      // Só trata `child_answer` como evidência de vínculo quando o resultado confirmou sem recusa.
      if (res && !res.is_error && !resText.includes('erro_nao_ligada')) {
        names.add(outbound.child);
      }
    }
  }
  const renames = [...renamed];
  for (const [from, to] of renames) if (names.has(from)) names.add(to);
  for (const [from, to] of renames.reverse()) if (names.has(to)) names.add(from);
  return names;
}

export type CoordinationFeedKind = 'from_child' | 'direct_from_child' | 'to_child' | 'internal' | 'notice';
export type CoordinationOutboundKind = 'new_session' | 'send' | 'child_answer';

export interface CoordinationFeedItem {
  id: string;
  kind: CoordinationFeedKind;
  outboundKind?: CoordinationOutboundKind;
  /** Nome da filha ligada (ausente em notas internas sem destinatário específico). */
  child?: string;
  /** Quem mandou o aviso automático (`plugin pmedico`, `parada`). */
  source?: string;
  text: string;
  ts?: number | null;
  /** Indica alerta de pergunta ou erro estrutural vindo da filha. */
  alert?: 'question' | 'error';
}

export interface CoordinationUpdateItem {
  id: string;
  text: string;
  ts?: number | null;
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
  ev: Pick<ChatEvent, 'kind' | 'tool_name' | 'tool_input'>,
): { child: string; text: string; outboundKind: CoordinationOutboundKind } | null {
  if (ev.kind !== 'tool_use') return null;
  const tool = (ev.tool_name ?? '').toLowerCase();
  const short = tool.includes('__') ? tool.slice(tool.lastIndexOf('__') + 2) : tool;
  if (short !== 'send' && short !== 'new_session' && short !== 'child_answer') return null;
  if (!ev.tool_input || typeof ev.tool_input !== 'object') return null;
  const input = ev.tool_input as Record<string, unknown>;
  const rawChild = pickString(input, ['alvo', 'nome', 'session', 'name', 'child']);
  if (!rawChild) return null;
  const machine = short === 'new_session' && !rawChild.includes('::') ? pickString(input, ['machine']) : '';
  const child = machine ? `${machine}::${rawChild}` : rawChild;
  const text = pickString(input, ['texto', 'initial_prompt', 'message', 'text', 'prompt', 'answer', 'resposta'])
    || summarizeAnswers(input.answers);
  if (!text) return null;
  return { child, text, outboundKind: short };
}

/**
 * Monta o feed bilateral e os boletins `[coord-update]` do painel flutuante de coordenação em duas passadas,
 * preservando envios iniciais e recados diretos mesmo para filhas já encerradas.
 */
export function buildCoordinationFeed(
  events: readonly ChatEvent[],
  knownChildren: ReadonlySet<string>,
  /** Com o filtro ligado: se o turno está em curso. Sem ele, o texto do meio do turno está na conversa. */
  running?: boolean,
  /** Nome antigo → novo das filhas que o cliente viu mudar de nome na lista. */
  renamed?: ReadonlyMap<string, string>,
): { items: CoordinationFeedItem[]; updates: CoordinationUpdateItem[]; hiddenCount: number; directCount: number; noticeCount: number } {
  const asked = childRenames(events);
  const childNames = collectKnownCoordinationChildren(events, knownChildren, asked);
  for (const [from, to] of renamed ?? []) if (childNames.has(to)) childNames.add(from);
  const newer = new Map([...(renamed ?? []), ...asked]);
  // O histórico guarda o nome da época; o nome em uso por uma filha viva é dela, e não de quem o deixou.
  const currentName = (name: string): string => {
    const seen = new Set([name]);
    let now = name;
    while (!knownChildren.has(now)) {
      const next = newer.get(now);
      if (!next || seen.has(next)) break;
      seen.add(next);
      now = next;
    }
    return now;
  };
  const inner = running === undefined ? null : midTurn(events, childNames, running).texts;

  const items: CoordinationFeedItem[] = [];
  const updates: CoordinationUpdateItem[] = [];
  let hiddenCount = 0;
  let directCount = 0;
  let noticeCount = 0;

  for (let i = 0; i < events.length; i += 1) {
    const ev = events[i];
    if (ev.kind === 'user_msg' && typeof ev.text === 'string') {
      const parsed = classifyCoordinationPeer(ev.text, childNames);
      if (parsed?.kind === 'notice') {
        hiddenCount += 1;
        noticeCount += 1;
        items.push({ id: `notice-${ev.id || i}`, kind: 'notice', source: parsed.source, text: parsed.body, ts: ev.ts });
      } else if (parsed) {
        hiddenCount += 1;
        if (parsed.direct) directCount += 1;
        items.push({
          id: `in-${ev.id || i}`,
          kind: parsed.direct ? 'direct_from_child' : 'from_child',
          child: currentName(parsed.sender),
          text: parsed.body,
          ts: ev.ts,
          alert: classifyChildAlert(parsed.body),
        });
      }
      continue;
    }
    if (isAgentSpeech(ev) && typeof ev.text === 'string') {
      if (isUpdateCoordReply(ev.text)) {
        hiddenCount += 1;
        updates.push({
          id: `upd-${ev.id || i}`,
          text: stripUpdateCoordPrefix(ev.text),
          ts: ev.ts,
        });
        continue;
      }
      if (isInternalCoordReply(ev.text) || inner?.has(ev)) {
        hiddenCount += 1;
        items.push({
          id: `note-${ev.id || i}`,
          kind: 'internal',
          text: stripInternalCoordPrefix(ev.text),
          ts: ev.ts,
        });
        continue;
      }
    }
    const outbound = extractOutboundChildCall(ev);
    if (outbound && childNames.has(outbound.child)) {
      items.push({
        id: `out-${ev.id || i}`,
        kind: 'to_child',
        outboundKind: outbound.outboundKind,
        child: currentName(outbound.child),
        text: outbound.text,
        ts: ev.ts,
      });
    }
  }
  // Vale a última palavra com cada filha: a resposta à pergunta ou o recado seguinte tiram o alerta.
  const spoken = new Set<string>();
  for (let i = items.length - 1; i >= 0; i -= 1) {
    const item = items[i];
    if (!item.child) continue;
    if (spoken.has(item.child)) item.alert = undefined;
    spoken.add(item.child);
  }
  // Mais recentes primeiro na aba Atualizações.
  updates.reverse();
  return { items, updates, hiddenCount, directCount, noticeCount };
}
