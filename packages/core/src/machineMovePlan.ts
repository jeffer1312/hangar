// O que a janela da mudança de máquina decide sem rede: quem vai junto, os arquivos fora do git, o peso e o andamento.
import { machineMoveReasonText, machineMoveRefusalText } from './machineMove';
import type { MachineMoveLoad, MachineMovePreview, MachineMoveRefusal } from './machineMove';
import { machineMoveFailed } from './handoff';
import { fmtBytes } from './format';
import type { SessionInfo } from './types';
import * as m from './paraglide/messages';

/** As outras do grupo que estão na mesma máquina e podem ir: a linha do orquestrador e a que já está de mudança ficam. */
export function machineMoveCompanions<S extends SessionInfo>(session: S, rows: readonly S[]): S[] {
  if (!session.pair_gid) return [];
  return rows.filter((row) => row.name !== session.name && row.pair_gid === session.pair_gid && row.provider !== 'orq'
    && !(row.handoff?.machine && !machineMoveFailed(row.handoff)));
}

/** Uma sessão que vai, com a prévia dela. */
export interface MachineMoveRider { name: string; preview: MachineMovePreview }

/** Um item fora do git na tela: `session` é a primeira da pasta. `fresh`: novo e sem commit, que vai se ninguém desmarcar. `shown`: a outra
 * máquina o recebe; `sendable`: e dá para mandar. `packed`: o que ele pesa no pacote. */
export interface MachineMoveChip {
  key: string; path: string; bytes: number; packed: number; hint: 'secret' | 'rebuilt' | 'stays' | null;
  folder: string; session: string; deletes: boolean; fresh: boolean; shown: boolean; sendable: boolean;
}

/** A partir disto o arquivo novo pesa na ida e aparece antes dos outros. */
const HEAVY = 1024 * 1024;
const rank = (chip: MachineMoveChip) => (!chip.fresh ? 1 : chip.bytes >= HEAVY ? 0 : 2);

/** Os itens de cada pasta uma vez só: as sessões que a dividem levam os mesmos. */
export function machineMoveChips(riders: readonly MachineMoveRider[]): MachineMoveChip[] {
  const folders = new Set<string>();
  return riders.flatMap(({ name, preview }) => {
    const folder = preview.folder ?? name;
    if (folders.has(folder)) return [];
    folders.add(folder);
    const chip = (path: string, rest: Pick<MachineMoveChip, 'bytes' | 'packed' | 'hint' | 'fresh' | 'shown' | 'sendable'>): MachineMoveChip =>
      ({ key: `${folder}\n${path}`, path, folder, session: name, deletes: preview.deletes, ...rest });
    const takes = preview.files_room !== null;
    return [
      ...preview.fresh.map(({ path, bytes, packed, stays }) => chip(path, { bytes, packed, hint: stays ? 'stays' : null, fresh: true, shown: true, sendable: !stays })),
      ...(preview.ignored ?? []).map(({ path, bytes, hint, blocked }) => chip(path, { bytes, packed: bytes, hint, fresh: false, shown: takes, sendable: takes && !blocked })),
    ];
  }).sort((a, b) => rank(a) - rank(b));
}

/** Acima disto, a pessoa marca: um item enorme não vai sem ela ver. */
const STARTS_UP_TO = 100 * 1024 * 1024;

/** Vem marcado o que não se acusa de nada; a senha e o que se refaz lá, não. */
export const machineMoveStartsPicked = (chip: MachineMoveChip): boolean =>
  chip.sendable && chip.hint === null && (chip.fresh || chip.bytes <= STARTS_UP_TO);

const leftIn = (folder: string, chips: readonly MachineMoveChip[], picked: ReadonlySet<string>) =>
  chips.filter((chip) => chip.fresh && chip.folder === folder && !picked.has(chip.key));

/** As sessões que vão, já sem o peso dos arquivos novos que ficam aqui. */
export function machineMoveLighter(riders: readonly MachineMoveRider[], chips: readonly MachineMoveChip[], picked: ReadonlySet<string>): MachineMoveRider[] {
  return riders.map(({ name, preview }) => {
    const left = sum(leftIn(preview.folder ?? name, chips, picked).map((chip) => chip.packed));
    const { conversation } = preview;
    const whole = conversation.mode === 'summary' && conversation.over !== undefined && conversation.over <= left;
    // A conversa que volta a ir inteira ocupa o espaço que os arquivos teriam.
    const room = (preview.files_room ?? 0) + Math.max(0, left - (preview.over ?? 0)) - (whole ? conversation.bytes ?? 0 : 0);
    return { name, preview: { ...preview, bytes: Math.max(0, preview.bytes - left), over: preview.over === null ? null : Math.max(0, preview.over - left),
      files_room: preview.files_room === null ? null : Math.max(0, room),
      conversation: whole ? { ...conversation, mode: 'native', reason: null } : conversation } };
  });
}

/** O que ainda falta desmarcar para caber lá; `riders` já de `machineMoveLighter`. */
export const machineMoveExcess = (riders: readonly MachineMoveRider[]): number => Math.max(0, ...riders.map(({ preview }) => preview.over ?? 0));

const sum = (values: readonly number[]) => values.reduce((total, value) => total + value, 0);

/** Os escolhidos de alguma sessão passam do que cabe lá. */
export function machineMoveOverRoom(riders: readonly MachineMoveRider[], chips: readonly MachineMoveChip[]): boolean {
  return riders.some(({ name, preview }) => preview.files_room !== null
    && sum(chips.filter((chip) => !chip.fresh && chip.folder === (preview.folder ?? name)).map((chip) => chip.bytes)) > preview.files_room);
}

/** O que vai e o que fica, dito em todas as sessões da pasta: a cópia de lá é uma só, e a primeira que chegar leva os arquivos. */
export function machineMoveLoad(riders: readonly MachineMoveRider[], chips: readonly MachineMoveChip[], picked: ReadonlySet<string>): MachineMoveLoad {
  const [own, ...others] = riders.map(({ name, preview }) => ({ name,
    files: chips.filter((chip) => !chip.fresh && chip.folder === (preview.folder ?? name) && picked.has(chip.key)).map((chip) => chip.path),
    leave: leftIn(preview.folder ?? name, chips, picked).map((chip) => chip.path) }));
  return { files: own?.files ?? [], leave: own?.leave ?? [], also: others };
}

/** A pasta daqui que sairia fica, por causa de um arquivo novo desmarcado. */
export const machineMoveFolderStays = (chips: readonly MachineMoveChip[], picked: ReadonlySet<string>): boolean =>
  chips.some((chip) => chip.deletes && chip.fresh && !picked.has(chip.key));

/** O que some daqui com a pasta e não foi marcado; o que se refaz não entra. */
export const machineMoveLost = (chips: readonly MachineMoveChip[], picked: ReadonlySet<string>): string[] =>
  chips.filter((chip) => chip.deletes && !leftIn(chip.folder, chips, picked).length && chip.hint !== 'rebuilt' && !picked.has(chip.key)).map((chip) => chip.path);

/** O peso de cada sessão (conversa e git) e o dos arquivos, para a barra. */
export function machineMoveWeight(riders: readonly MachineMoveRider[], picked: readonly MachineMoveChip[]): { sessions: number[]; files: number; total: number } {
  const sessions = riders.map(({ preview }) => preview.bytes + (preview.conversation.mode === 'native' ? preview.conversation.bytes ?? 0 : 0));
  const files = sum(picked.filter((chip) => !chip.fresh).map((chip) => chip.bytes));
  return { sessions, files, total: sum(sessions) + files };
}

/** Como as conversas vão: inteiras ou, nas que não cabem, o resumo com o motivo. */
export function machineMoveWeightText(riders: readonly MachineMoveRider[]): string {
  const short = riders.filter(({ preview }) => preview.conversation.mode === 'summary');
  if (!short.length) return riders.length > 1 ? m.machine_move_weight_whole() : m.machine_move_weight_whole_one();
  const names = short.map((rider) => rider.name).join(', ');
  const reason = machineMoveReasonText(short[0].preview.conversation.reason);
  return reason ? m.machine_move_weight_summary({ names, reason }) : m.machine_move_weight_summary_plain({ names });
}

/** "3 commits · 7 arquivos alterados"; o que é zero não aparece. */
export function machineMoveGitText(p: MachineMovePreview): string {
  const files = p.changed + p.untracked;
  return [
    p.local_commits === 1 ? m.machine_move_git_commits_one() : p.local_commits > 1 ? m.machine_move_git_commits({ n: p.local_commits }) : null,
    files === 1 ? m.machine_move_git_files_one() : files > 1 ? m.machine_move_git_files({ n: files }) : null,
  ].filter(Boolean).join(' · ');
}

export type MachineMoveStepKind = 'queued' | 'turn' | 'preparing' | 'sending' | 'opening' | 'returning' | 'done' | 'failed' | 'stopped' | 'silent';

/** Onde uma sessão está na ida. `part`: de 0 a 1, para a barra. `seen`: a linha dela já mostrou a mudança. */
export interface MachineMoveStep { kind: MachineMoveStepKind; part: number; bytes: number | null; reason: string | null; seen: boolean }

export const MACHINE_MOVE_WAITING: MachineMoveStep = { kind: 'queued', part: 0, bytes: null, reason: null, seen: false };

export const machineMoveRefused = (refusal: MachineMoveRefusal | null): MachineMoveStep =>
  ({ kind: 'failed', part: 0, bytes: null, reason: refusal ? machineMoveRefusalText(refusal) : null, seen: true });

export const machineMoveSettled = (step: MachineMoveStep): boolean => step.kind === 'done' || step.kind === 'failed' || step.kind === 'stopped';

/** O próximo passo pela linha daqui (`here`) e pela de lá (`there`). A linha que sai daqui depois de abrir lá é o fim. */
export function machineMoveStep(prev: MachineMoveStep, here: SessionInfo | undefined, there: boolean, id: string): MachineMoveStep {
  if (machineMoveSettled(prev)) return prev;
  const h = here?.handoff?.machine && here.handoff.move_id === id ? here.handoff : null;
  if (!h) {
    if (!here) return there || prev.kind === 'opening' || prev.kind === 'silent' ? { ...prev, kind: 'done', part: 1 } : prev;
    // Sem a mudança na linha: cancelada ou desfeita. Antes de ela aparecer, a lista é que ainda não chegou.
    return prev.seen ? { ...prev, kind: 'stopped', part: 0 } : prev;
  }
  const step = (kind: MachineMoveStepKind, part: number, bytes: number | null = null): MachineMoveStep => ({ kind, part, bytes, reason: null, seen: true });
  if (machineMoveFailed(h)) return { ...machineMoveRefused(h.code ? { code: h.code, detail: null } : null) };
  if (h.uncertain) return step('silent', 0.94);
  switch (h.move_phase) {
    case 'parked': case 'packed': return step('preparing', 0.05);
    case 'restoring': return step('returning', 0);
    case 'sent': {
      const total = h.package_bytes ?? 0;
      const sent = Math.min(h.sent_bytes ?? 0, total);
      return step('sending', total ? 0.08 + 0.8 * (sent / total) : 0.08, sent || total || null);
    }
    case 'opening': return step('opening', 0.94);
    case 'closing_source': return step('opening', 0.98);
    case 'complete': return step('done', 1);
    default: return step(here?.state === 'working' ? 'turn' : 'queued', 0);
  }
}

export function machineMoveStepText(step: MachineMoveStep, machine: string): string {
  switch (step.kind) {
    case 'queued': return m.machine_move_step_queued();
    case 'turn': return m.machine_move_step_turn();
    case 'preparing': return m.machine_move_step_preparing();
    case 'sending': return step.bytes ? m.machine_move_step_sending({ size: fmtBytes(step.bytes) }) : m.machine_move_step_preparing();
    case 'opening': return m.machine_move_step_opening({ machine });
    case 'returning': return m.machine_move_restoring();
    case 'done': return m.machine_move_step_done({ machine });
    case 'silent': return m.machine_move_step_silent({ machine });
    case 'stopped': return m.machine_move_step_stopped();
    case 'failed': return step.reason ? m.machine_move_step_failed({ reason: step.reason }) : m.machine_move_step_stopped();
  }
}

/** O título e a frase da ida: andando, e como acabou. `end`: todas foram, algumas ou nenhuma. */
export function machineMoveHeadline(steps: readonly MachineMoveStep[], machine: string): { title: string; sub: string; end: 'all' | 'some' | 'none' | null } {
  const total = steps.length;
  if (!steps.every(machineMoveSettled)) {
    return { title: m.machine_move_taking({ machine }), sub: total > 1 ? m.machine_move_taking_sub() : m.machine_move_taking_sub_one(), end: null };
  }
  const n = steps.filter((step) => step.kind === 'done').length;
  if (n === 0) return { title: m.machine_move_end_none(), sub: total > 1 ? m.machine_move_end_none_sub() : m.machine_move_end_none_sub_one(), end: 'none' };
  if (n < total) return { title: m.machine_move_end_some({ n, total, machine }), sub: m.machine_move_end_some_sub(), end: 'some' };
  return total > 1
    ? { title: m.machine_move_end_group({ machine }), sub: m.machine_move_end_group_sub({ n }), end: 'all' }
    : { title: m.machine_move_end_one({ machine }), sub: m.machine_move_end_one_sub(), end: 'all' };
}
