// Continuar a sessão em outra máquina: as rotas do dono na máquina da sessão e a leitura tolerante da prévia.
import { apiFetchForServer, getIdentificadorEm } from './api';
import { mensagemDeErro } from './errosApi';
import { fmtBytes } from './format';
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
  /** `bytes`: o tamanho da conversa inteira; servidor de antes não o manda. */
  /** `over`: no resumo por tamanho, quanto tirar dos arquivos novos para ela ir inteira. */
  conversation: { mode: 'native' | 'summary' | null; reason: string | null; bytes?: number; over?: number };
  route: MachineMoveRoute | null;
  cwd_there: string | null;
  clone: boolean;
  ignored_deleted: string[];
  /** `keep`: não se refaz lá (`.env`, banco local, chave); vem primeiro. */
  ignored_left: { path: string; bytes: number; keep?: boolean }[];
  /** Tudo que o git ignora na pasta; `null` = servidor de antes, que não leva arquivo nem grupo. */
  ignored: MachineMoveIgnored[] | null;
  /** O que é novo e vai com o git, se a pessoa não desmarcar; a pasta inteira nova é um item só. */
  fresh: { path: string; bytes: number }[];
  /** Recusada só pelo tamanho: quanto tirar dos arquivos novos para caber lá. */
  over: number | null;
  /** A pasta daqui sai quando a sessão vai. */
  deletes: boolean;
  /** Quanto cabe lá dos arquivos fora do git; `null` = a outra máquina não os recebe. */
  files_room: number | null;
  /** A pasta da sessão aqui: as sessões da mesma pasta dividem os arquivos. */
  folder: string | null;
  warnings: MachineMoveRefusal[];
}

/** `hint`: por que não vem marcado (pode ter senha, dá para refazer lá). */
export interface MachineMoveIgnored { path: string; bytes: number; keep: boolean; hint: 'secret' | 'rebuilt' | null }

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

const IRREPLACEABLE = /(^|\/)(\.env[^/]*|[^/]*\.(db|sqlite3?|pem|key))\/?$/i;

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
    conversation: { mode, reason: str(conv?.reason), bytes: num(conv?.bytes) || undefined, ...(typeof conv?.over === 'number' ? { over: num(conv.over) } : {}) },
    route,
    cwd_there: str(o.cwd_there),
    clone: o.clone === true,
    ignored_deleted: list(o.ignored_deleted).filter((p): p is string => typeof p === 'string'),
    ignored_left: list(o.ignored_left).flatMap((e) => {
      const path = str(obj(e)?.path);
      const keep = obj(e)?.keep;
      // Servidor de antes da marca: vale o nome.
      return path ? [{ path, bytes: num(obj(e)?.bytes), ...((typeof keep === 'boolean' ? keep : IRREPLACEABLE.test(path)) ? { keep: true } : {}) }] : [];
    }),
    ignored: Array.isArray(o.ignored) ? o.ignored.flatMap((e) => {
      const item = obj(e);
      const path = str(item?.path);
      const hint = item?.hint === 'secret' || item?.hint === 'rebuilt' ? item.hint : null;
      return path ? [{ path, bytes: num(item?.bytes), keep: item?.keep === true, hint }] : [];
    }) : null,
    fresh: list(o.fresh).flatMap((e) => {
      const path = str(obj(e)?.path);
      return path ? [{ path, bytes: num(obj(e)?.bytes) }] : [];
    }),
    over: typeof o.over === 'number' ? num(o.over) : null,
    deletes: o.deletes === true,
    files_room: typeof o.files_room === 'number' ? num(o.files_room) : null,
    folder: str(o.folder),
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

/** A máquina aceita a sessão, inteira ou depois de a pessoa desmarcar arquivos novos. */
export const machineMoveUsable = (p: MachineMovePreview): boolean => p.ok || p.over !== null;

/** O que vai além da própria sessão: os arquivos fora do git, os novos que ficam aqui e as outras do grupo, cada uma com os da pasta dela. */
export interface MachineMoveLoad { files: string[]; leave: string[]; also: { name: string; files: string[]; leave: string[] }[] }
export interface MachineMoveStarted { id: string; others: { session: string; id: string | null; refusal: MachineMoveRefusal | null }[] }

// Cada sessão do grupo confere o git daqui e reserva o nome lá antes da resposta.
const START_WAIT = 90_000;

/** Campo vazio não vai: o servidor de antes recusa o que não conhece. */
export async function startMachineMove(server: Server, name: string, machine: string, load?: MachineMoveLoad): Promise<MachineMoveStarted> {
  const filled = ({ files, leave }: { files: string[]; leave: string[] }) => ({ ...(files.length ? { files } : {}), ...(leave.length ? { leave } : {}) });
  const body = { machine, ...(load ? filled(load) : {}), ...(load?.also.length ? { also: load.also.map((other) => ({ name: other.name, ...filled(other) })) } : {}) };
  const raw = obj(await apiFetchForServer<unknown>(server, sessionPath(name), { method: 'POST', body: JSON.stringify(body) }, START_WAIT));
  return {
    id: str(raw?.id) ?? '',
    others: list(raw?.others).flatMap((e) => {
      const session = str(obj(e)?.session);
      return session ? [{ session, id: str(obj(e)?.id), refusal: refusalOf(obj(e)?.refusal) }] : [];
    }),
  };
}

/** Só vale enquanto a mudança espera o fim do turno. */
export function cancelMachineMove(server: Server, name: string): Promise<void> {
  return apiFetchForServer<void>(server, sessionPath(name), { method: 'DELETE' });
}

/** A recusa do "Voltar aqui" que admite voltar sem a confirmação de lá: a máquina da sessão manda `params.force`. */
export const machineMoveBackCanForce = (e: unknown): boolean =>
  (e as { envelope?: { params?: { force?: unknown } } } | null)?.envelope?.params?.force === true;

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

// Frase de cada código que a pessoa vê na linha ou na janela, a mesma do nativo; mapa explícito para o tipo do Paraglide valer.
const MOVE_CODE_TEXT: Record<string, () => string> = {
  machine_move_git_in_progress: m.machine_move_code_git_in_progress,
  machine_move_git_submodule: m.machine_move_code_git_submodule,
  machine_move_git_lfs: m.machine_move_code_git_lfs,
  machine_move_git_sparse: m.machine_move_code_git_sparse,
  machine_move_git_no_origin: m.machine_move_code_git_no_origin,
  machine_move_git_empty: m.machine_move_code_git_empty,
  machine_move_git_too_big: m.machine_move_code_git_too_big,
  machine_move_git_base_missing: m.machine_move_code_git_base_missing,
  machine_move_git_branch_diverged: m.machine_move_code_git_branch_diverged,
  machine_move_git_branch_checked_out: m.machine_move_code_git_branch_checked_out,
  machine_move_git_dest_exists: m.machine_move_code_git_dest_exists,
  machine_move_git_verify_failed: m.machine_move_code_git_verify_failed,
  machine_move_git_undo_incomplete: m.machine_move_code_git_undo_incomplete,
  machine_move_git_failed: m.machine_move_code_git_failed,
  machine_move_name_taken: m.machine_move_code_name_taken,
  machine_move_provider_missing: m.machine_move_code_provider_missing,
  machine_move_engine_missing: m.machine_move_code_engine_missing,
  machine_move_no_account: m.machine_move_code_no_account,
  machine_move_no_space: m.machine_move_code_no_space,
  machine_move_repo_unavailable: m.machine_move_code_repo_unavailable,
  machine_move_package_too_big: m.machine_move_code_package_too_big,
  machine_move_package_hash_mismatch: m.machine_move_code_package_hash_mismatch,
  machine_move_conversation_diverged: m.machine_move_code_conversation_diverged,
  machine_move_conversation_other_path: m.machine_move_code_conversation_other_path,
  machine_move_conversation_not_portable: m.machine_move_code_conversation_not_portable,
  machine_move_peer_outdated: m.machine_move_code_peer_outdated,
  machine_move_peer_unreachable: m.machine_move_code_peer_unreachable,
  machine_move_offer_expired: m.machine_move_code_offer_expired,
  machine_move_already_opened: m.machine_move_code_already_opened,
  machine_move_interrupted: m.machine_move_code_interrupted,
  machine_move_undone: m.machine_move_code_undone,
  group_move_pending: m.machine_move_code_group_move_pending,
  machine_move_file_name: m.machine_move_code_file_name,
  machine_move_file_unreadable: m.machine_move_code_file_unreadable,
  machine_move_files_corrupt: m.machine_move_code_files_corrupt,
  machine_move_files_io: m.machine_move_code_files_io,
  machine_move_files_outdated: m.machine_move_code_files_outdated,
  machine_move_files_unlisted: m.machine_move_code_files_unlisted,
};

/** A frase do código da mudança; `null` quando ele não tem. */
export const machineMoveCodeText = (code: string): string | null => (own(MOVE_CODE_TEXT, code) ? MOVE_CODE_TEXT[code]() : null);

export const machineMoveRefusalText = (r: MachineMoveRefusal): string =>
  (own(CODE_TEXT, r.code) ? CODE_TEXT[r.code]() : null) ?? machineMoveCodeText(r.code) ?? mensagemDeErro(r.code) ?? r.detail ?? r.code;

/** Os avisos da prévia; o dos ignorados perdidos já sai nas linhas dos arquivos. */
export const machineMoveWarnings = (p: MachineMovePreview): string[] =>
  p.warnings.filter((w) => w.code !== 'machine_move_ignored_lost').map(machineMoveRefusalText);

const SUMMARY_REASON: Record<string, () => string> = {
  other_path: m.machine_move_reason_other_path,
  unproven_format: m.machine_move_reason_unproven_format,
  too_big: m.machine_move_reason_too_big,
  peer_outdated: m.machine_move_reason_peer_outdated,
  no_space: m.machine_move_reason_no_space,
};

/** Por que a conversa vai em resumo; motivo novo aparece como veio. */
export const machineMoveReasonText = (reason: string | null): string | null =>
  reason ? (own(SUMMARY_REASON, reason) ? SUMMARY_REASON[reason]() : reason) : null;

/** Como a conversa vai: inteira, com o tamanho, ou resumo com o motivo; `null` quando o servidor não disse. */
export function machineMoveConversationText(c: MachineMovePreview['conversation']): string | null {
  if (c.mode === 'native') return c.bytes ? `${m.machine_move_conversation_native()} · ${fmtBytes(c.bytes)}` : m.machine_move_conversation_native();
  if (c.mode !== 'summary') return null;
  const reason = machineMoveReasonText(c.reason);
  return reason ? `${m.machine_move_conversation_summary()} · ${reason}` : m.machine_move_conversation_summary();
}

const LEFT_SHOWN = 4;

/** Os ignorados que não vão, com o tamanho; além de `LEFT_SHOWN`, só a conta do resto, menos os que não se refazem lá. `null` sem nenhum. */
export function machineMoveLeftText(left: MachineMovePreview['ignored_left']): string | null {
  if (!left.length) return null;
  const shown = Math.max(LEFT_SHOWN, left.filter((f) => f.keep).length);
  const files = left.slice(0, shown).map((f) => `${f.path} (${fmtBytes(f.bytes)})`).join(', ');
  const rest = left.slice(shown);
  if (!rest.length) return m.machine_move_left({ files });
  const size = fmtBytes(rest.reduce((sum, f) => sum + f.bytes, 0));
  return m.machine_move_left({ files: m.machine_move_left_more({ files, n: rest.length, size }) });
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
  if (!machineMoveUsable(p)) return { text: p.refusal ? machineMoveRefusalText(p.refusal) : m.machine_move_status_refused(), selectable: false };
  const repo = p.clone ? m.machine_move_status_clone() : m.machine_move_status_has_repo();
  return { text: open > 0 ? `${repo} · ${open === 1 ? m.machine_move_sessions_one() : m.machine_move_status_sessions({ n: open })}` : repo, selectable: true };
}
