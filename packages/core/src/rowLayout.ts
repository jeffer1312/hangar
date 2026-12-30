// O que cada linha da lista de sessões e cada aba do tablet mostram, em que ordem e onde. Porte do
// `row_layout.rs` do app nativo: mesmas faixas, limites, recusas e leitura tolerante. Os padrões são
// os do desenho de hoje do celular, para quem nunca abre o editor não ver mudança.

import { basename, cwdParts, isOrq, waitsForUser } from './format';
import { loopBadge } from './loop';
import { parseStatusLine, sessionContextPct } from './statusline';
import type { SessionInfo } from './types';

export type RowView = 'list' | 'tabs';
export type RowSlot = 'line1' | 'line2' | 'line3' | 'line4' | 'line5' | 'main' | 'below' | 'plate' | 'hidden';
/** A peça sem o jeito; o nome é o mesmo da telemetria (`row_<vista>_<peça>`). */
export type RowPiece =
  | 'name' | 'no_terminal' | 'badges' | 'group' | 'review' | 'questions' | 'orphan' | 'engine' | 'sync' | 'diff' | 'context' | 'spacer'
  | 'model' | 'plan' | 'loop' | 'limit' | 'dirty' | 'working_time' | 'children' | 'ports' | 'cost' | 'waiting' | 'queue'
  | 'account' | 'time' | 'summary' | 'machine' | 'folder' | 'branch' | 'repo';
/** O jeito da peça; o nome é o da chave `native_row_layout_look_<jeito>`. */
/** `auto` (só da branch): ícone de ramo só na branch da worktree, como a lista do celular sempre desenhou. */
export type RowLook = 'auto' | 'icon_and_name' | 'name_only' | 'icon_only' | 'dot_and_name' | 'dot_only' | 'short' | 'clock' | 'one_line' | 'two_lines';
export interface RowItem { piece: RowPiece; look?: RowLook }
export type RowMark = 'large' | 'small' | 'none';
/** `auto` é o de sempre de cada vista. */
export type RowStateShow = 'auto' | 'badge' | 'end' | 'text';
export type RowHeight = 'fit' | 'same';
/** Como o grupo se liga às sessões dele: árvore, a faixa de cor na borda, ou só o recuo. */
export type RowGroupLines = 'tree' | 'strip' | 'none';
export type RowSlots = [RowSlot, RowItem[]][];

export interface RowViewLayout {
  slots: RowSlots;
  /** Distribuição anterior à escolha de um modelo, sem sobrescrever a aparência atual. */
  ownSlots?: RowSlots;
  mark: RowMark;
  state: RowStateShow;
  /** Anel de contexto em volta da marca; não tem lugar nas faixas. */
  ring: boolean;
  height: RowHeight;
  /** Só a lista desenha; as abas guardam o valor sem usar. */
  groupLines: RowGroupLines;
}

export interface RowLayout {
  version: 1;
  list: RowViewLayout;
  tabs: RowViewLayout;
  /** O que estava sob o nome antes do Compacto: o Completo devolve o mesmo. */
  tabsBelowSaved: RowItem[] | null;
  /** A marca de sem terminal guardada saiu da linha principal (e volta para lá); ausente vale `true`, o caso de sempre. */
  tabsTerminalFromMain?: boolean;
}

export type RowRefusal =
  | { kind: 'name_always_shows' }
  | { kind: 'name_stays_in_tab' }
  | { kind: 'plate_takes_machine_and_account' }
  | { kind: 'line_full'; capacity: number }
  | { kind: 'unknown_slot' };

export type RowEdit = { ok: true; view: RowViewLayout; piece: RowPiece } | { ok: false; refusal: RowRefusal };

/** Toda peça, uma de cada, na ordem do editor. */
export const ROW_PIECES: readonly RowPiece[] = [
  'name', 'no_terminal', 'badges', 'group', 'review', 'questions', 'orphan', 'engine', 'sync', 'diff', 'context', 'spacer',
  'model', 'plan', 'loop', 'limit', 'dirty', 'working_time', 'children', 'ports', 'cost', 'waiting', 'queue',
  'account', 'time', 'summary', 'machine', 'folder', 'branch', 'repo',
];

const LABEL_LOOKS: readonly RowLook[] = ['icon_and_name', 'name_only', 'icon_only'];
const LOOKS: Partial<Record<RowPiece, readonly RowLook[]>> = {
  account: ['dot_and_name', 'dot_only'],
  time: ['short', 'clock'],
  summary: ['one_line', 'two_lines'],
  machine: LABEL_LOOKS,
  folder: LABEL_LOOKS,
  branch: ['auto', ...LABEL_LOOKS],
  repo: LABEL_LOOKS,
};

/** Os jeitos da peça, na ordem do menu; peça de um jeito só devolve lista vazia. */
export const rowLooks = (piece: RowPiece): readonly RowLook[] => LOOKS[piece] ?? [];

/** A peça no primeiro jeito dela. */
export function firstItem(piece: RowPiece): RowItem {
  const look = rowLooks(piece)[0];
  return look ? { piece, look } : { piece };
}

const item = (piece: RowPiece, look?: RowLook): RowItem => (look ? { piece, look } : { piece });

export const EXTRA_LINES: readonly RowSlot[] = ['line4', 'line5'];
export const VIEW_SLOTS: Record<RowView, readonly RowSlot[]> = {
  list: ['line1', 'line2', 'line3', 'hidden'],
  tabs: ['main', 'below', 'plate', 'hidden'],
};

/** Quantas peças cabem além do nome e dos espaços: passou disso a linha cortaria o que estivesse no fim. */
export function slotCapacity(slot: RowSlot): number {
  switch (slot) {
    case 'main': return 5;
    case 'below': return 4;
    // A plaquinha é baixinha: só cabem a máquina e a conta.
    case 'plate': return 2;
    case 'hidden': return Infinity;
    default: return 8;
  }
}

/** As peças que contam no limite da faixa: o nome e os espaços não contam. */
export const countedItems = (items: readonly RowItem[]) => items.filter((i) => i.piece !== 'name' && i.piece !== 'spacer').length;

export const slotItems = (view: RowViewLayout, slot: RowSlot): RowItem[] => view.slots.find(([s]) => s === slot)?.[1] ?? [];

/** Onde a peça está agora. */
export function findPiece(view: RowViewLayout, piece: RowPiece): [RowSlot, number] | null {
  for (const [slot, items] of view.slots) {
    const at = items.findIndex((i) => i.piece === piece);
    if (at >= 0) return [slot, at];
  }
  return null;
}

/** A peça está numa faixa à vista (fora de Ocultos). */
export function pieceShown(view: RowViewLayout, piece: RowPiece): boolean {
  const at = findPiece(view, piece);
  return !!at && at[0] !== 'hidden';
}

const cloneSlots = (slots: RowSlots): RowSlots => slots.map(([s, items]) => [s, items.map((i) => ({ ...i }))]);
const cloneView = (view: RowViewLayout): RowViewLayout => ({ ...view, slots: cloneSlots(view.slots) });

/** A pessoa tirou a peça do lugar ou do jeito de fábrica da lista: o que enxuga a linha não a esconde. */
export function pickedInList(view: RowViewLayout, piece: RowPiece): boolean {
  const place = (v: RowViewLayout) => {
    const at = findPiece(v, piece);
    return at ? `${at[0]}:${slotItems(v, at[0])[at[1]].look ?? ''}` : '';
  };
  const factory = listDefault();
  if (place(view) !== place(factory)) return true;
  // Trocou de lado com uma vizinha de fábrica da mesma linha. Só o índice não diz: a peça nova posta antes o muda.
  const now = findPiece(view, piece);
  const from = findPiece(factory, piece);
  if (!now || !from) return false;
  const row = slotItems(view, now[0]);
  return slotItems(factory, from[0]).some((i, n) => {
    if (i.piece === piece || i.piece === 'spacer') return false;
    const at = row.findIndex((p) => p.piece === i.piece);
    return at >= 0 && (at < now[1]) !== (n < from[1]);
  });
}

/** As peças que entraram depois do desenho de antes: começam ocultas. */
const NEWER: readonly RowItem[] = [...(['model', 'plan', 'loop', 'limit', 'dirty', 'working_time', 'children', 'ports', 'cost', 'waiting', 'queue'] as const).map((p) => item(p)), item('repo', 'icon_and_name')];

function listDefault(): RowViewLayout {
  return {
    slots: [
      ['line1', [item('name'), item('no_terminal'), item('questions'), item('badges'), item('review'), item('spacer'), item('time', 'short')]],
      ['line2', [item('summary', 'one_line')]],
      // A pasta é texto puro, e o ícone de ramo só marca a branch da worktree, como sempre foi.
      ['line3', [item('engine'), item('folder', 'name_only'), item('branch', 'auto'), item('group'), item('sync'), item('diff'),
        item('machine', 'icon_and_name'), item('account', 'dot_and_name')]],
      // A linha das marcas de sem pai, limite e continuar sozinho já existia no celular: entra como a 4ª.
      ['line4', [item('orphan'), item('limit'), item('loop')]],
      ['hidden', [item('context'), ...NEWER.filter((i) => i.piece !== 'loop' && i.piece !== 'limit')]],
    ],
    mark: 'large', state: 'auto', ring: true, height: 'fit', groupLines: 'tree',
  };
}

const belowFull = (): RowItem[] => [item('folder', 'icon_and_name'), item('branch', 'icon_and_name'), item('sync')];

function tabsDefault(full: boolean): RowViewLayout {
  const main = [item('name'), ...(full ? [item('no_terminal')] : []), item('spacer'), item('review'), item('questions')];
  const hidden = [item('badges'), item('group'), item('time', 'short'), item('summary', 'one_line'), item('orphan'), item('engine'), item('diff'),
    item('context'), item('account', 'dot_and_name'), ...NEWER];
  return {
    slots: [
      ['main', main],
      ['below', full ? belowFull() : []],
      ['plate', [item('machine', 'icon_and_name')]],
      ['hidden', full ? hidden : [item('no_terminal'), ...belowFull(), ...hidden]],
    ],
    mark: 'large', state: 'auto', ring: true, height: 'fit', groupLines: 'strip',
  };
}

export function defaultRowLayout(tabsFull: boolean): RowLayout {
  return { version: 1, list: listDefault(), tabs: tabsDefault(tabsFull), tabsBelowSaved: null };
}

export function moveItem(view: RowViewLayout, from: [RowSlot, number], to: [RowSlot, number]): RowEdit {
  const moving = slotItems(view, from[0])[from[1]];
  if (!moving || !view.slots.some(([s]) => s === from[0]) || !view.slots.some(([s]) => s === to[0])) return { ok: false, refusal: { kind: 'unknown_slot' } };
  if (moving.piece === 'name' && to[0] === 'hidden') return { ok: false, refusal: { kind: 'name_always_shows' } };
  if (moving.piece === 'name' && (to[0] === 'plate' || to[0] === 'below')) return { ok: false, refusal: { kind: 'name_stays_in_tab' } };
  if (to[0] === 'plate' && moving.piece !== 'machine' && moving.piece !== 'account') return { ok: false, refusal: { kind: 'plate_takes_machine_and_account' } };
  if (from[0] !== to[0] && moving.piece !== 'name' && moving.piece !== 'spacer' && countedItems(slotItems(view, to[0])) >= slotCapacity(to[0])) {
    return { ok: false, refusal: { kind: 'line_full', capacity: slotCapacity(to[0]) } };
  }
  const next = cloneView(view);
  slotItems(next, from[0]).splice(from[1], 1);
  // Espaço guardado não serve para nada: sai de vez.
  if (moving.piece === 'spacer' && to[0] === 'hidden') return { ok: true, view: next, piece: 'spacer' };
  const target = slotItems(next, to[0]);
  const at = from[0] === to[0] && from[1] < to[1] ? to[1] - 1 : to[1];
  target.splice(Math.min(Math.max(at, 0), target.length), 0, { ...moving });
  return { ok: true, view: next, piece: moving.piece };
}

/** Troca o jeito da peça no lugar; outra peça não entra por aqui. */
export function setItemLook(view: RowViewLayout, at: [RowSlot, number], next: RowItem): RowViewLayout | null {
  const current = slotItems(view, at[0])[at[1]];
  if (!current || current.piece !== next.piece || !rowLooks(next.piece).includes(next.look as RowLook)) return null;
  const out = cloneView(view);
  slotItems(out, at[0])[at[1]] = { ...next };
  return out;
}

export function addSpacer(view: RowViewLayout, slot: RowSlot): RowViewLayout {
  if (slot === 'hidden' || slot === 'plate' || !view.slots.some(([s]) => s === slot)) return view;
  const out = cloneView(view);
  slotItems(out, slot).push(item('spacer'));
  return out;
}

export function removeSpacer(view: RowViewLayout, at: [RowSlot, number]): RowViewLayout {
  if (slotItems(view, at[0])[at[1]]?.piece !== 'spacer') return view;
  const out = cloneView(view);
  slotItems(out, at[0]).splice(at[1], 1);
  return out;
}

/** Acrescenta a próxima linha; `null` quando já tem todas. */
export function addLine(view: RowViewLayout): { view: RowViewLayout; line: RowSlot } | null {
  const line = EXTRA_LINES.find((l) => !view.slots.some(([s]) => s === l));
  if (!line) return null;
  // Na ordem da releitura: antes da linha extra que vem depois dela, senão antes de Ocultos.
  const after = EXTRA_LINES.slice(EXTRA_LINES.indexOf(line) + 1);
  const out = cloneView(view);
  let at = out.slots.findIndex(([s]) => after.includes(s) || s === 'hidden');
  if (at < 0) at = out.slots.length;
  out.slots.splice(at, 0, [line, []]);
  return { view: out, line };
}

/** Tira uma linha acrescentada; o que estava nela vai para Ocultos. */
export function removeLine(view: RowViewLayout, line: RowSlot): RowViewLayout {
  if (!EXTRA_LINES.includes(line)) return view;
  const at = view.slots.findIndex(([s]) => s === line);
  if (at < 0) return view;
  const out = cloneView(view);
  const [, items] = out.slots.splice(at, 1)[0];
  const kept = items.filter((i) => i.piece !== 'spacer');
  // O nome nunca some: volta para o começo da linha 1.
  if (kept.some((i) => i.piece === 'name')) slotItems(out, 'line1').unshift(item('name'));
  slotItems(out, 'hidden').push(...kept.filter((i) => i.piece !== 'name'));
  return out;
}

export const canAddLine = (view: RowViewLayout) => EXTRA_LINES.some((l) => !view.slots.some(([s]) => s === l));

export const belowVisible = (view: RowViewLayout) => slotItems(view, 'below').some((i) => i.piece !== 'spacer');

/** As faixas à vista com as peças que têm dado nesta sessão; `same` guarda a faixa vazia para a altura não mudar. */
export function visibleLines(view: RowViewLayout, has: (piece: RowPiece) => boolean): [RowSlot, RowItem[]][] {
  const out: [RowSlot, RowItem[]][] = [];
  for (const [slot, items] of view.slots) {
    if (slot === 'hidden') continue;
    const shown = items.filter((i) => i.piece === 'spacer' || has(i.piece));
    const empty = shown.every((i) => i.piece === 'spacer');
    if (!empty) out.push([slot, shown]);
    else if (view.height === 'same') out.push([slot, []]);
  }
  return out;
}

const isSlot = (v: unknown): v is RowSlot => typeof v === 'string' && ['line1', 'line2', 'line3', 'line4', 'line5', 'main', 'below', 'plate', 'hidden'].includes(v);
const isPiece = (v: unknown): v is RowPiece => typeof v === 'string' && (ROW_PIECES as readonly string[]).includes(v);
const pickOf = <T extends string>(v: unknown, list: readonly T[], fallback: T): T => (typeof v === 'string' && (list as readonly string[]).includes(v) ? v as T : fallback);

/** Uma peça do arquivo: desconhecida fica de fora; jeito desconhecido vira o primeiro dela. */
function readItem(raw: unknown): RowItem | null {
  const piece = typeof raw === 'string' ? raw : raw && typeof raw === 'object' ? (raw as { piece?: unknown }).piece : null;
  if (!isPiece(piece)) return null;
  const looks = rowLooks(piece);
  if (!looks.length) return item(piece);
  const look = raw && typeof raw === 'object' ? (raw as { look?: unknown }).look : null;
  return item(piece, pickOf(look, looks, looks[0]));
}

/** Conserta o que veio guardado: faixas da vista na ordem, uma de cada peça, nome à vista, o que faltar em Ocultos. */
export function normalizeView(view: RowViewLayout, kind: RowView): RowViewLayout {
  const extra = kind === 'list' ? EXTRA_LINES.filter((l) => view.slots.some(([s]) => s === l)) : [];
  const order = [...VIEW_SLOTS[kind].filter((s) => s !== 'hidden'), ...extra, 'hidden' as RowSlot];
  const slots: RowSlots = order.map((s) => [s, []]);
  const seen = new Set<RowPiece>();
  const target = (slot: RowSlot) => slots.find(([s]) => s === slot)?.[1];
  for (const [slot, items] of view.slots) {
    const into = target(slot);
    if (!into) continue;
    for (const it of items) {
      if (it.piece === 'spacer') { if (slot !== 'hidden' && slot !== 'plate') into.push(it); continue; }
      if (seen.has(it.piece)) continue;
      seen.add(it.piece);
      into.push(it);
    }
  }
  const nameAt = slots.findIndex(([, items]) => items.some((i) => i.piece === 'name'));
  if (nameAt >= 0 && ['hidden', 'plate', 'below'].includes(slots[nameAt][0])) {
    const items = slots[nameAt][1];
    items.splice(items.findIndex((i) => i.piece === 'name'), 1);
    slots[0][1].unshift(item('name'));
  } else if (!seen.has('name')) {
    slots[0][1].unshift(item('name'));
    seen.add('name');
  }
  const strays: RowItem[] = [];
  const plate = target('plate');
  if (plate) {
    const keep = plate.filter((i) => i.piece === 'machine' || i.piece === 'account');
    strays.push(...plate.filter((i) => i.piece !== 'machine' && i.piece !== 'account'));
    plate.splice(0, plate.length, ...keep);
  }
  // Guardado à mão com a faixa lotada: o que passa do limite vai para Ocultos.
  for (const [slot, items] of slots) {
    if (slot === 'hidden') continue;
    let counted = 0;
    const keep = items.filter((i) => {
      if (i.piece === 'name' || i.piece === 'spacer') return true;
      counted += 1;
      if (counted > slotCapacity(slot)) { strays.push(i); return false; }
      return true;
    });
    items.splice(0, items.length, ...keep);
  }
  const hidden = target('hidden')!;
  hidden.push(...strays);
  hidden.push(...ROW_PIECES.filter((p) => p !== 'spacer' && !seen.has(p)).map(firstItem));
  return { ...view, slots };
}

/** Leitura tolerante: peça, faixa ou valor desconhecidos ficam de fora em vez de perder a escolha inteira. */
function readView(raw: unknown, kind: RowView, fallback: RowViewLayout): RowViewLayout {
  if (!raw || typeof raw !== 'object') return cloneView(fallback);
  const value = raw as Record<string, unknown>;
  const readSlots = (rows: unknown[]): RowSlots => rows.flatMap((pair): RowSlots => {
    if (!Array.isArray(pair) || !isSlot(pair[0]) || !Array.isArray(pair[1])) return [];
    return [[pair[0], pair[1].map(readItem).filter((i): i is RowItem => !!i)]];
  });
  const slots = Array.isArray(value.slots) ? readSlots(value.slots) : cloneSlots(fallback.slots);
  const own = kind === 'list' && Array.isArray(value.ownSlots) ? readSlots(value.ownSlots) : [];
  return normalizeView({
    slots,
    ...(own.some(([slot, items]) => LIST_LINE_SLOTS.includes(slot) && items.some((i) => i.piece === 'name')) ? { ownSlots: own } : {}),
    mark: pickOf(value.mark, ['large', 'small', 'none'] as const, fallback.mark),
    state: pickOf(value.state, ['auto', 'badge', 'end', 'text'] as const, fallback.state),
    ring: typeof value.ring === 'boolean' ? value.ring : fallback.ring,
    height: pickOf(value.height, ['fit', 'same'] as const, fallback.height),
    groupLines: pickOf(value.groupLines, ['tree', 'strip', 'none'] as const, fallback.groupLines),
  }, kind);
}

/** O guardado do Compacto: sem nome nem repetição, e só o que cabe sob o nome (mais a marca de sem terminal). */
function validSaved(saved: readonly RowItem[]): RowItem[] {
  const seen = new Set<RowPiece>();
  let below = 0;
  return saved.filter((i) => {
    if (i.piece === 'name') return false;
    if (i.piece === 'spacer') return true;
    if (seen.has(i.piece)) return false;
    seen.add(i.piece);
    if (i.piece === 'no_terminal') return true;
    below += 1;
    return below <= slotCapacity('below');
  });
}

/** Compacto: o que estava sob o nome vai a Ocultos, guardado para o Completo devolver. */
export function tabsCompact(layout: RowLayout): RowLayout {
  const tabs = cloneView(layout.tabs);
  const below = slotItems(tabs, 'below');
  // Guardada inteira, com os espaços: o Completo devolve a faixa como estava.
  const kept = below.splice(0, below.length);
  // A marca de sem terminal só existia no Completo: no Compacto ela sai da aba junto da linha de baixo.
  const main = slotItems(tabs, 'main');
  const nt = main.findIndex((i) => i.piece === 'no_terminal');
  if (nt >= 0) kept.push(...main.splice(nt, 1));
  if (kept.every((i) => i.piece === 'spacer')) return layout;
  slotItems(tabs, 'hidden').push(...kept.filter((i) => i.piece !== 'spacer'));
  // Posta sob o nome pela pessoa, ela volta para lá, e não para a linha principal.
  const fromMain = !kept.some((i, at) => i.piece === 'no_terminal' && at < kept.length - (nt >= 0 ? 1 : 0));
  return { ...layout, tabs, tabsBelowSaved: kept, tabsTerminalFromMain: fromMain };
}

/**
 * Completo: volta o que estava, ou o padrão. Só sai de Ocultos: a peça que a pessoa pôs noutra faixa durante o
 * Compacto fica onde ela pôs.
 */
export function tabsFull(layout: RowLayout): RowLayout {
  if (belowVisible(layout.tabs)) return layout;
  const saved = layout.tabsBelowSaved ? validSaved(layout.tabsBelowSaved) : [];
  const usesSaved = saved.some((i) => i.piece !== 'spacer');
  const tabs = cloneView(layout.tabs);
  const wanted = (usesSaved ? saved : [...belowFull(), item('no_terminal')])
    .filter((i) => i.piece === 'spacer' || findPiece(tabs, i.piece)?.[0] !== 'main' && findPiece(tabs, i.piece)?.[0] !== 'plate');
  for (const it of wanted) {
    if (it.piece === 'spacer') continue;
    const at = findPiece(tabs, it.piece);
    if (at) slotItems(tabs, at[0]).splice(at[1], 1);
  }
  // A marca de sem terminal fica sob o nome só quando foi de lá que ela saiu.
  const terminalBelow = usesSaved && layout.tabsTerminalFromMain === false;
  const below = slotItems(tabs, 'below');
  below.splice(0, below.length, ...wanted.filter((i) => terminalBelow || i.piece !== 'no_terminal'));
  for (const it of wanted.filter((i) => !terminalBelow && i.piece === 'no_terminal')) {
    const main = slotItems(tabs, 'main');
    if (countedItems(main) < slotCapacity('main')) {
      const name = main.findIndex((i) => i.piece === 'name');
      main.splice(name >= 0 ? name + 1 : 0, 0, it);
    } else slotItems(tabs, 'hidden').push(it);
  }
  const next: RowLayout = { ...layout, tabs, tabsBelowSaved: null };
  delete next.tabsTerminalFromMain;
  return next;
}

/** O Completo/Compacto das abas (preferência do tablet) manda na faixa sob o nome quando os dois discordam. */
export function alignTabs(layout: RowLayout, full: boolean): RowLayout {
  if (belowVisible(layout.tabs) === full) return layout;
  return full ? tabsFull(layout) : tabsCompact(layout);
}

/** Voltar ao padrão só da vista aberta; as abas voltam no Completo/Compacto em que estão. */
export function resetRowView(layout: RowLayout, view: RowView): RowLayout {
  if (view === 'list') return { ...layout, list: listDefault() };
  return { ...layout, tabs: tabsDefault(belowVisible(layout.tabs)), tabsBelowSaved: null };
}

/** Modelos prontos da lista, do mais enxuto ao mais cheio. */
export type RowPreset = 'lean' | 'balanced' | 'full';
export const ROW_PRESETS: readonly RowPreset[] = ['lean', 'balanced', 'full'];

/** As linhas de cada modelo, da 1ª em diante; o que não está aqui vai para Ocultos. */
const PRESET_LINES: Record<RowPreset, readonly (readonly RowPiece[])[]> = {
  lean: [['name', 'badges', 'spacer', 'time'], ['summary']],
  balanced: [
    ['name', 'badges', 'review', 'questions', 'spacer', 'time'],
    ['summary'],
    ['machine', 'branch', 'sync', 'diff'],
  ],
  full: [
    ['name', 'no_terminal', 'badges', 'review', 'questions', 'spacer', 'account', 'time'],
    ['summary'],
    ['machine', 'repo', 'folder', 'branch', 'sync', 'diff', 'dirty'],
    ['model', 'context', 'cost', 'plan', 'working_time', 'waiting', 'queue'],
    ['group', 'engine', 'orphan', 'children', 'loop', 'ports', 'limit'],
  ],
};
const LIST_LINE_SLOTS: readonly RowSlot[] = ['line1', 'line2', 'line3', ...EXTRA_LINES];

/** A lista arrumada pelo modelo: só muda as peças de lugar; o jeito de cada uma e a aparência ficam como estavam. */
export function applyRowPreset(view: RowViewLayout, preset: RowPreset | null): RowViewLayout {
  const current = new Map(view.slots.flatMap(([, items]) => items).filter((i) => i.piece !== 'spacer').map((i) => [i.piece, i]));
  if (preset === null) {
    const { ownSlots, ...layout } = view;
    if (!ownSlots || activeRowPreset(view) === null) return view;
    const slots: RowSlots = ownSlots.map(([slot, items]) => [slot, items.map((i) => ({ ...(current.get(i.piece) ?? i) }))]);
    return normalizeView({ ...layout, slots }, 'list');
  }
  const ownSlots = activeRowPreset(view) === null ? cloneSlots(view.slots) : view.ownSlots;
  const lines = PRESET_LINES[preset];
  const slots: RowSlots = LIST_LINE_SLOTS.slice(0, Math.max(3, lines.length))
    .map((slot, i) => [slot, (lines[i] ?? []).map((piece) => ({ ...(current.get(piece) ?? firstItem(piece)) }))]);
  const shown = new Set(lines.flat());
  const hidden = [...current.values()].filter((i) => !shown.has(i.piece)).map((i) => ({ ...i }));
  return normalizeView({ ...view, ...(ownSlots ? { ownSlots } : {}), slots: [...slots, ['hidden', hidden]] }, 'list');
}

/** O modelo que a lista segue agora; `null` é "do meu jeito". Linha vazia a mais e jeito das peças não contam. */
export function activeRowPreset(view: RowViewLayout): RowPreset | null {
  const placed = (pieces: readonly (readonly RowPiece[])[]) => pieces.map((line) => line.join(' ')).join('\n').trimEnd();
  const now = placed(LIST_LINE_SLOTS.map((slot) => slotItems(view, slot).map((i) => i.piece)));
  return ROW_PRESETS.find((preset) => placed(PRESET_LINES[preset]) === now) ?? null;
}

/** O guardado no aparelho; `bad` quando o texto não é JSON (quem lê guarda o texto ao lado). */
export function parseRowLayout(text: string | null | undefined, full: boolean): { layout: RowLayout; bad: boolean } {
  const fallback = defaultRowLayout(full);
  if (!text) return { layout: fallback, bad: false };
  let value: unknown;
  try { value = JSON.parse(text); } catch { return { layout: fallback, bad: true }; }
  if (!value || typeof value !== 'object' || Array.isArray(value)) return { layout: fallback, bad: true };
  const v = value as Record<string, unknown>;
  const saved = Array.isArray(v.tabsBelowSaved) ? v.tabsBelowSaved.map(readItem).filter((i): i is RowItem => !!i) : null;
  const layout: RowLayout = {
    version: 1,
    list: readView(v.list, 'list', fallback.list),
    tabs: readView(v.tabs, 'tabs', fallback.tabs),
    tabsBelowSaved: saved,
    ...(typeof v.tabsTerminalFromMain === 'boolean' ? { tabsTerminalFromMain: v.tabsTerminalFromMain } : {}),
  };
  return { layout: alignTabs(layout, full), bad: false };
}

/** O que a pessoa vê igual: as faixas à vista e as escolhas fixas; a ordem de Ocultos e o guardado do Compacto não contam. */
export function rowLayoutLooksLike(a: RowLayout, b: RowLayout): boolean {
  const seen = (v: RowViewLayout) => JSON.stringify([v.slots.filter(([s]) => s !== 'hidden'), v.mark, v.state, v.ring, v.height]);
  return seen(a.list) === seen(b.list) && a.list.groupLines === b.list.groupLines && seen(a.tabs) === seen(b.tabs);
}

/** Linhas da lista além das três de base, nos valores da telemetria. */
const LIST_LINES = ['three', 'four', 'five'] as const;

/**
 * O retrato da escolha para a telemetria, nos nomes de `SETTINGS` (hangar-telemetry): onde cada peça está e as
 * escolhas fixas. As abas só entram no tablet, onde a barra existe.
 */
export function rowLayoutTelemetry(saved: RowLayout, full: boolean, tablet: boolean): Record<string, string> {
  // O que a pessoa vê: as abas no Completo/Compacto em que o tablet está.
  const layout = alignTabs(saved, full);
  const out: Record<string, string> = {
    row_layout: rowLayoutLooksLike(layout, defaultRowLayout(full)) ? 'default' : 'custom',
    row_list_lines: LIST_LINES[EXTRA_LINES.filter((l) => layout.list.slots.some(([s]) => s === l)).length],
    row_list_group_lines: layout.list.groupLines,
  };
  const views: [string, RowViewLayout][] = tablet ? [['list', layout.list], ['tabs', layout.tabs]] : [['list', layout.list]];
  for (const [name, view] of views) {
    out[`row_${name}_mark`] = view.mark;
    out[`row_${name}_state`] = view.state;
    out[`row_${name}_ring`] = view.ring ? 'on' : 'off';
    out[`row_${name}_height`] = view.height;
    for (const piece of ROW_PIECES) {
      if (piece === 'name' || piece === 'spacer') continue;
      out[`row_${name}_${piece}`] = findPiece(view, piece)?.[0] ?? 'hidden';
    }
  }
  return out;
}

/** O que a lista sabe da sessão além dela: se a máquina aparece e quantas filhas ligadas ela tem. */
export interface RowContext { multi: boolean; children: number }

/** O estado que os tempos contam: esperando você (pergunta aberta vence) ou trabalhando sem limite; o resto não conta. */
export function timedState(s: Pick<SessionInfo, 'state' | 'limited' | 'pending_questions' | 'awaiting_reply'>): 'working' | 'waiting' | null {
  if (waitsForUser(s)) return 'waiting';
  return s.state === 'working' && s.limited !== true ? 'working' : null;
}

/** O nome da worktree como a linha o mostra (a pasta dela); sem worktree, nada. */
const worktreeName = (s: SessionInfo) => {
  const path = s.worktree_path ?? (s.worktree ? s.cwd : null);
  return path ? basename(path) : null;
};

/**
 * Se a sessão tem o dado da peça, pelas mesmas regras com que a linha a desenha: o editor avisa quando nenhuma aberta
 * tem, e a prévia escolhe a mais completa.
 */
export function pieceHasData(piece: RowPiece, s: SessionInfo & { outside?: unknown; accountTag?: unknown }, ctx: RowContext): boolean {
  const wt = s.worktree_gone ? null : worktreeName(s);
  switch (piece) {
    case 'name': case 'spacer': case 'review': return true;
    case 'no_terminal': return s.headless === true;
    case 'badges': return !!(s.asleep || isOrq(s) || s.tracked === false || s.outside);
    case 'group': return !!s.pair_gid;
    case 'questions': return (s.pending_questions ?? 0) > 0;
    case 'orphan': return !!s.orphaned_from;
    case 'engine': return s.provider === 'claude' && !!s.engine && !isOrq(s);
    case 'sync': return (s.git_ahead ?? 0) > 0 || (s.git_behind ?? 0) > 0;
    case 'diff': return (s.git_added ?? 0) > 0 || (s.git_removed ?? 0) > 0;
    case 'context': return sessionContextPct(s) !== null;
    case 'account': return !!s.accountTag || /^(claude|codex):/.test(s.conta ?? '');
    case 'time': return !!s.last_activity;
    case 'summary': return !!(s.question || (s.state === 'working' && s.label) || (s.state === 'idle' && s.last_reply)
      || (s.state === 'dead' && s.problema));
    case 'machine': return ctx.multi;
    case 'folder': {
      const base = cwdParts(s.cwd).base;
      return !!s.cwd && base !== s.name && base !== worktreeName(s);
    }
    case 'branch': return !!(wt || s.branch);
    case 'repo': return !!s.repo;
    case 'model': return !!s.model || !!parseStatusLine(s.status_line, s)?.model;
    case 'plan': return (s.plan_total ?? 0) > 0;
    case 'loop': return loopBadge(s.loop_status, s.loop_iter, s.loop_max) !== null;
    case 'limit': return s.limited === true;
    case 'dirty': return (s.git_dirty ?? 0) > 0;
    case 'working_time': return timedState(s) === 'working';
    case 'waiting': return timedState(s) === 'waiting';
    case 'children': return ctx.children > 0;
    case 'ports': return (s.ports?.length ?? 0) > 0;
    case 'cost': return (parseStatusLine(s.status_line, s)?.costUsd ?? 0) > 0;
    case 'queue': return (s.queue_waiting ?? 0) > 0;
  }
}
