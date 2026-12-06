// Continuar a sessão em outra máquina: as rotas do dono na máquina da sessão e a leitura tolerante da prévia.
import { apiFetchForServer, getIdentificadorEm } from './api';
import { mensagemDeErro } from './errosApi';
import type { Server } from './servers';
import * as m from './paraglide/messages';

export type MachineMoveRoute = 'lan' | 'saved' | 'connect';
export interface MachineMoveRefusal { code: string; detail: string | null }
export interface MachineMovePreview {
  machine: string;
  ok: boolean;
  refusal: MachineMoveRefusal | null;
  branch: string | null;
  local_commits: number;
  changed: number;
  staged: number;
  untracked: number;
  bytes: number;
  conversation: { mode: 'native' | 'summary' | null; reason: string | null };
  route: MachineMoveRoute | null;
  cwd_there: string | null;
  clone: boolean;
  ignored_deleted: string[];
  ignored_left: { path: string; bytes: number }[];
  warnings: MachineMoveRefusal[];
}

// A abertura do pacote lá pode levar o clone inteiro; a prévia só pergunta a B, sem reservar nada.
const PREVIEW_WAIT = 20_000;

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj | null => (v && typeof v === 'object' && !Array.isArray(v) ? v as Obj : null);
const str = (v: unknown): string | null => (typeof v === 'string' && v ? v : null);
const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : 0);
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const refusalOf = (v: unknown): MachineMoveRefusal | null => {
  const o = obj(v);
  const code = str(o?.code);
  return code ? { code, detail: str(o?.detail) } : null;
};

/** Campo que falta ou chega com outro tipo vira o vazio dele: servidor mais novo ou mais velho não derruba a janela. */
export function readMachineMovePreview(raw: unknown, machine: string): MachineMovePreview {
  const o = obj(raw) ?? {};
  const conv = obj(o.conversation);
  const mode = conv?.mode === 'native' || conv?.mode === 'summary' ? conv.mode : null;
  const route = o.route === 'lan' || o.route === 'saved' || o.route === 'connect' ? o.route : null;
  return {
    machine: str(o.machine) ?? machine,
    ok: o.ok === true,
    refusal: refusalOf(o.refusal),
    branch: str(o.branch),
    local_commits: num(o.local_commits),
    changed: num(o.changed),
    staged: num(o.staged),
    untracked: num(o.untracked),
    bytes: num(o.bytes),
    conversation: { mode, reason: str(conv?.reason) },
    route,
    cwd_there: str(o.cwd_there),
    clone: o.clone === true,
    ignored_deleted: list(o.ignored_deleted).filter((p): p is string => typeof p === 'string'),
    ignored_left: list(o.ignored_left).flatMap((e) => {
      const path = str(obj(e)?.path);
      return path ? [{ path, bytes: num(obj(e)?.bytes) }] : [];
    }),
    warnings: list(o.warnings).flatMap((w) => refusalOf(w) ?? []),
  };
}

const sessionPath = (name: string) => `/api/sessions/${encodeURIComponent(name)}/move`;

/** Prévia da mudança para `machine` (o id que a máquina informa). Máquina da sessão sem a rota rejeita com `old`. */
export async function getMachineMovePreview(server: Server, name: string, machine: string): Promise<MachineMovePreview> {
  try {
    const raw = await apiFetchForServer<unknown>(server, `${sessionPath(name)}/preview?machine=${encodeURIComponent(machine)}`, undefined, PREVIEW_WAIT);
    return readMachineMovePreview(raw, machine);
  } catch (e) {
    const err = e as { status?: number; code?: string };
    // 404 sem código: quem não tem a rota é a máquina da sessão, não a de destino.
    if (err?.status === 404 && !err.code) throw Object.assign(e as Error, { old: true });
    throw e;
  }
}

export function startMachineMove(server: Server, name: string, machine: string): Promise<{ id: string }> {
  return apiFetchForServer<{ id: string }>(server, sessionPath(name), { method: 'POST', body: JSON.stringify({ machine }) }, PREVIEW_WAIT);
}

/** Só vale enquanto a mudança espera o fim do turno. */
export function cancelMachineMove(server: Server, name: string): Promise<void> {
  return apiFetchForServer<void>(server, sessionPath(name), { method: 'DELETE' });
}

/** "Voltar aqui": sem `force`, só com o desfazer confirmado pela máquina de destino. */
export function machineMoveBack(server: Server, id: string, force = false): Promise<void> {
  return apiFetchForServer<void>(server, `/api/machine-moves/${encodeURIComponent(id)}/back`, {
    method: 'POST', body: JSON.stringify(force ? { force: true } : {}),
  }, PREVIEW_WAIT);
}

/** O id que a máquina informa, sem rede: o que o app já confirmou ao aprender um endereço dela. */
export const knownMachineId = (server: Server): string | null => server.lan?.id || server.remote?.id || server.connect?.id || null;

/** O id da máquina: o já aprendido ou o que ela responde agora; `null` quando não responde. */
export async function machineIdOf(server: Server): Promise<string | null> {
  const known = knownMachineId(server);
  if (known) return known;
  return getIdentificadorEm(server, undefined, 5000).then((r) => r.identificador || null, () => null);
}

/** Texto de erro de uma chamada destas rotas: a frase do código, senão a mensagem sem o "409: " da frente. */
export function machineMoveErrorText(e: unknown): string {
  const err = e as { code?: string; message?: string };
  return (err?.code && mensagemDeErro(err.code)) || String(err?.message ?? e).replace(/^\d{3}: /, '');
}

// Código vindo do servidor nunca pode cair num nome herdado do protótipo (`toString`).
const own = (map: object, key: string) => Object.prototype.hasOwnProperty.call(map, key);

// O `detail` do servidor sai sempre em português: os códigos que a janela mostra têm frase própria.
// Os dois do estado da outra máquina falam como as outras linhas da janela.
const CODE_TEXT: Record<string, () => string> = {
  machine_move_peer_outdated: m.machine_move_status_old,
  machine_move_peer_unreachable: m.machine_move_status_offline,
  machine_move_share_closes: m.machine_move_warning_share_closes,
  machine_move_ports_close: m.machine_move_warning_ports_close,
  machine_move_child_status_local: m.machine_move_warning_child_status_local,
};

export const machineMoveRefusalText = (r: MachineMoveRefusal): string =>
  (own(CODE_TEXT, r.code) ? CODE_TEXT[r.code]() : null) ?? mensagemDeErro(r.code) ?? r.detail ?? r.code;

/** Os avisos da prévia; o dos ignorados perdidos já sai nas linhas dos arquivos. */
export const machineMoveWarnings = (p: MachineMovePreview): string[] =>
  p.warnings.filter((w) => w.code !== 'machine_move_ignored_lost').map(machineMoveRefusalText);

const SUMMARY_REASON: Record<string, () => string> = {
  other_path: m.machine_move_reason_other_path,
  unproven_format: m.machine_move_reason_unproven_format,
};

/** Como a conversa vai: inteira, ou resumo com o motivo; `null` quando o servidor não disse. */
export function machineMoveConversationText(c: MachineMovePreview['conversation']): string | null {
  if (c.mode === 'native') return m.machine_move_conversation_native();
  if (c.mode !== 'summary') return null;
  const reason = c.reason ? (own(SUMMARY_REASON, c.reason) ? SUMMARY_REASON[c.reason]() : c.reason) : null;
  return reason ? `${m.machine_move_conversation_summary()} · ${reason}` : m.machine_move_conversation_summary();
}

export type MachineMoveCandidateState =
  | { state: 'loading' } | { state: 'offline' } | { state: 'failed'; error: string } | { state: 'ready'; preview: MachineMovePreview };

/** O estado de uma máquina na janela e se ela pode ser escolhida; `open` = sessões abertas lá. */
export function machineMoveCandidate(c: MachineMoveCandidateState, open: number): { text: string; selectable: boolean } {
  switch (c.state) {
    case 'loading': return { text: m.machine_move_status_checking(), selectable: false };
    case 'offline': return { text: m.machine_move_status_offline(), selectable: false };
    case 'failed': return { text: m.machine_move_status_unread({ error: c.error }), selectable: false };
  }
  const p = c.preview;
  if (!p.ok) return { text: p.refusal ? machineMoveRefusalText(p.refusal) : m.machine_move_status_refused(), selectable: false };
  const repo = p.clone ? m.machine_move_status_clone() : m.machine_move_status_has_repo();
  return { text: open > 0 ? `${repo} · ${m.machine_move_status_sessions({ n: open })}` : repo, selectable: true };
}
