import type { RowLook, RowPiece, RowRefusal, RowSlot, RowView } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

// Os nomes são os do editor do PC: a mesma peça tem o mesmo nome nos dois apps.
const PIECES: Record<RowPiece, () => string> = {
  name: m.native_row_layout_item_name,
  no_terminal: m.native_row_layout_item_no_terminal,
  badges: m.native_row_layout_item_badges,
  group: m.native_row_layout_item_group,
  review: m.native_row_layout_item_review,
  questions: m.native_row_layout_item_questions,
  orphan: m.native_row_layout_item_orphan,
  engine: m.native_row_layout_item_engine,
  sync: m.native_row_layout_item_sync,
  diff: m.native_row_layout_item_diff,
  context: m.native_row_layout_item_context,
  spacer: m.native_row_layout_item_spacer,
  model: m.native_row_layout_item_model,
  plan: m.native_row_layout_item_plan,
  loop: m.native_row_layout_item_loop,
  limit: m.native_row_layout_item_limit,
  dirty: m.native_row_layout_item_dirty,
  working_time: m.native_row_layout_item_working_time,
  children: m.native_row_layout_item_children,
  ports: m.native_row_layout_item_ports,
  cost: m.native_row_layout_item_cost,
  waiting: m.native_row_layout_item_waiting,
  queue: m.native_row_layout_item_queue,
  account: m.native_row_layout_item_account,
  time: m.native_row_layout_item_time,
  summary: m.native_row_layout_item_summary,
  machine: m.native_row_layout_item_machine,
  folder: m.native_row_layout_item_folder,
  branch: m.native_row_layout_item_branch,
  repo: m.native_row_layout_item_repo,
};

const LOOKS: Record<RowLook, () => string> = {
  auto: m.mobile_row_layout_look_auto,
  icon_and_name: m.native_row_layout_look_icon_and_name,
  name_only: m.native_row_layout_look_name_only,
  icon_only: m.native_row_layout_look_icon_only,
  dot_and_name: m.native_row_layout_look_dot_and_name,
  dot_only: m.native_row_layout_look_dot_only,
  short: m.native_row_layout_look_short,
  clock: m.native_row_layout_look_clock,
  one_line: m.native_row_layout_look_one_line,
  two_lines: m.native_row_layout_look_two_lines,
};

const SLOTS: Record<RowSlot, () => string> = {
  line1: m.native_row_layout_slot_line1,
  line2: m.native_row_layout_slot_line2,
  line3: m.native_row_layout_slot_line3,
  line4: m.native_row_layout_slot_line4,
  line5: m.native_row_layout_slot_line5,
  main: m.native_row_layout_slot_main,
  below: m.native_row_layout_slot_below,
  plate: m.native_row_layout_slot_plate,
  hidden: m.native_row_layout_slot_hidden,
};

export const pieceName = (piece: RowPiece) => PIECES[piece]();
export const lookName = (look: RowLook) => LOOKS[look]();
export const slotName = (slot: RowSlot) => SLOTS[slot]();

/** A linha de baixo do nome da faixa. */
export function slotSub(slot: RowSlot): string | null {
  switch (slot) {
    case 'line1': return m.native_row_layout_slot_line1_sub();
    case 'line4': case 'line5': return m.native_row_layout_slot_extra_sub();
    case 'plate': return m.native_row_layout_slot_plate_sub();
    case 'hidden': return m.mobile_row_layout_hidden_sub();
    default: return null;
  }
}

export function refusalText(view: RowView, refusal: RowRefusal): string {
  switch (refusal.kind) {
    case 'name_always_shows': return m.native_row_layout_refused_name();
    case 'name_stays_in_tab': return m.native_row_layout_refused_tab();
    case 'line_full': return view === 'list'
      ? m.native_row_layout_refused_full_sidebar({ n: String(refusal.capacity) })
      : m.native_row_layout_refused_full_tabs({ n: String(refusal.capacity) });
    case 'plate_takes_machine_and_account': return m.native_row_layout_refused_plate();
    case 'unknown_slot': return m.mobile_row_layout_refused_unknown();
  }
}
