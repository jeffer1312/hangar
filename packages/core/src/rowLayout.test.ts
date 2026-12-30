import { describe, expect, it } from 'vitest';
import {
  ROW_PIECES, ROW_PRESETS, activeRowPreset, addLine, addSpacer, alignTabs, applyRowPreset, belowVisible, defaultRowLayout, findPiece, moveItem, parseRowLayout, pickedInList, pieceHasData,
  removeLine, removeSpacer, resetRowView, rowLayoutLooksLike, rowLayoutTelemetry, setItemLook, slotItems, tabsCompact, tabsFull,
  visibleLines, type RowItem, type RowViewLayout,
} from './rowLayout';
import type { SessionInfo } from './types';

const pieces = (items: readonly RowItem[]) => items.map((i) => i.piece);
const edited = (r: ReturnType<typeof moveItem>): RowViewLayout => { if (!r.ok) throw new Error(r.refusal.kind); return r.view; };

describe('padrão igual ao desenho de hoje', () => {
  it('lista: nome e marcas na 1ª, resumo na 2ª, git e placa na 3ª, sem pai/limite/loop na 4ª', () => {
    const l = defaultRowLayout(true).list;
    expect(pieces(slotItems(l, 'line1'))).toEqual(['name', 'no_terminal', 'questions', 'badges', 'review', 'spacer', 'time']);
    expect(slotItems(l, 'line2')).toEqual([{ piece: 'summary', look: 'one_line' }]);
    expect(pieces(slotItems(l, 'line3'))).toEqual(['engine', 'folder', 'branch', 'group', 'sync', 'diff', 'machine', 'account']);
    expect(slotItems(l, 'line3')[1]).toEqual({ piece: 'folder', look: 'name_only' });
    expect(slotItems(l, 'line3')[2]).toEqual({ piece: 'branch', look: 'auto' });
    expect(pieces(slotItems(l, 'line4'))).toEqual(['orphan', 'limit', 'loop']);
    expect(pieces(slotItems(l, 'hidden'))).toEqual(['context', 'model', 'plan', 'dirty', 'working_time', 'children', 'ports', 'cost', 'waiting', 'queue', 'repo']);
    expect([l.mark, l.state, l.ring, l.height, l.groupLines]).toEqual(['large', 'auto', true, 'fit', 'tree']);
  });

  it('abas no Completo: nome e sem terminal, revisão e perguntas no fim, pasta/branch/sincronia sob o nome, máquina na plaquinha', () => {
    const t = defaultRowLayout(true).tabs;
    expect(pieces(slotItems(t, 'main'))).toEqual(['name', 'no_terminal', 'spacer', 'review', 'questions']);
    expect(slotItems(t, 'below')).toEqual([{ piece: 'folder', look: 'icon_and_name' }, { piece: 'branch', look: 'icon_and_name' }, { piece: 'sync' }]);
    expect(pieces(slotItems(t, 'plate'))).toEqual(['machine']);
    expect(t.ring && belowVisible(t)).toBe(true);
  });

  it('abas no Compacto: nada sob o nome, e o sem terminal sai junto', () => {
    const t = defaultRowLayout(false).tabs;
    expect(pieces(slotItems(t, 'main'))).toEqual(['name', 'spacer', 'review', 'questions']);
    expect(belowVisible(t)).toBe(false);
    for (const p of ['no_terminal', 'folder', 'branch', 'sync'] as const) expect(findPiece(t, p)?.[0]).toBe('hidden');
  });

  it('toda peça uma vez em cada vista', () => {
    for (const layout of [defaultRowLayout(false), defaultRowLayout(true)]) {
      for (const view of [layout.list, layout.tabs]) {
        const all = view.slots.flatMap(([, items]) => pieces(items)).filter((p) => p !== 'spacer');
        expect(all.length).toBe(ROW_PIECES.length - 1);
        expect(new Set(all).size).toBe(all.length);
      }
    }
  });
});

describe('mover', () => {
  it('o nome não vai a Ocultos, e nada muda', () => {
    const l = defaultRowLayout(true).list;
    const before = JSON.stringify(l);
    expect(moveItem(l, ['line1', 0], ['hidden', 0])).toEqual({ ok: false, refusal: { kind: 'name_always_shows' } });
    expect(JSON.stringify(l)).toBe(before);
  });

  it('o nome fica na aba e a plaquinha só aceita máquina e conta', () => {
    const t = defaultRowLayout(true).tabs;
    expect(moveItem(t, ['main', 0], ['plate', 0])).toEqual({ ok: false, refusal: { kind: 'name_stays_in_tab' } });
    expect(moveItem(t, ['main', 0], ['below', 0])).toEqual({ ok: false, refusal: { kind: 'name_stays_in_tab' } });
    expect(moveItem(t, ['main', 1], ['plate', 0])).toEqual({ ok: false, refusal: { kind: 'plate_takes_machine_and_account' } });
    const account = findPiece(t, 'account')!;
    expect(pieces(slotItems(edited(moveItem(t, account, ['plate', 1])), 'plate'))).toEqual(['machine', 'account']);
  });

  it('linha cheia recusa e diz o limite; a linha nova aceita', () => {
    const l = defaultRowLayout(true).list;
    expect(moveItem(l, ['hidden', 0], ['line3', 0])).toEqual({ ok: false, refusal: { kind: 'line_full', capacity: 8 } });
    const r = addLine(l)!;
    expect(r.line).toBe('line5');
    const moved = moveItem(r.view, ['hidden', 0], ['line5', 0]);
    expect(moved.ok && moved.piece).toBe('context');
    expect(addLine(r.view)).toBeNull();
  });

  it('a plaquinha das abas cabe duas peças', () => {
    let t = defaultRowLayout(true).tabs;
    t = edited(moveItem(t, findPiece(t, 'account')!, ['plate', 1]));
    const machine = findPiece(t, 'machine')!;
    t = edited(moveItem(t, machine, ['hidden', 0]));
    expect(pieces(slotItems(t, 'plate'))).toEqual(['account']);
  });

  it('diz a peça e mantém uma de cada', () => {
    const l = defaultRowLayout(true).list;
    const r = moveItem(l, ['line3', 0], ['line2', 0]);
    expect(r.ok && r.piece).toBe('engine');
    const v = edited(r);
    expect(pieces(slotItems(v, 'line2'))).toEqual(['engine', 'summary']);
    expect(pieces(slotItems(v, 'line3'))).not.toContain('engine');
    const end = edited(moveItem(v, ['hidden', 0], ['line2', 9]));
    expect(pieces(slotItems(end, 'line2'))).toEqual(['engine', 'summary', 'context']);
  });

  it('dentro da mesma faixa cai onde soltou', () => {
    const l = defaultRowLayout(true).list;
    const v = edited(moveItem(l, ['line1', 0], ['line1', 3]));
    expect(pieces(slotItems(v, 'line1')).slice(0, 3)).toEqual(['no_terminal', 'questions', 'name']);
  });

  it('espaço levado a Ocultos some', () => {
    const l = defaultRowLayout(true).list;
    const v = edited(moveItem(l, ['line1', 5], ['hidden', 0]));
    expect(v.slots.some(([, items]) => items.some((i) => i.piece === 'spacer'))).toBe(false);
  });

  it('espaço novo entra no fim da faixa e sai pelo menu', () => {
    const l = addSpacer(defaultRowLayout(true).list, 'line2');
    expect(pieces(slotItems(l, 'line2'))).toEqual(['summary', 'spacer']);
    expect(pieces(slotItems(removeSpacer(l, ['line2', 1]), 'line2'))).toEqual(['summary']);
    expect(addSpacer(l, 'hidden')).toBe(l);
  });
});

describe('peça escolhida pela pessoa', () => {
  it('só fora do lugar ou do jeito de fábrica', () => {
    const l = defaultRowLayout(true).list;
    expect(pickedInList(l, 'branch')).toBe(false);
    const from = findPiece(l, 'branch')!;
    expect(pickedInList(edited(moveItem(l, from, ['line1', 1])), 'branch')).toBe(true);
    expect(pickedInList(edited(moveItem(l, from, [from[0], 0])), 'branch')).toBe(true);
    // Outra peça posta antes dela muda o índice, não a escolha. A linha cabe cinco: a última sai para ela entrar.
    const room = edited(moveItem(l, [from[0], slotItems(l, from[0]).length - 1], ['hidden', 0]));
    expect(pickedInList(edited(moveItem(room, findPiece(room, 'repo')!, [from[0], 0])), 'branch')).toBe(false);
  });
});

describe('jeito', () => {
  it('troca só o jeito; outra peça ou jeito que não é dela não entram', () => {
    const l = defaultRowLayout(true).list;
    const at = findPiece(l, 'machine')!;
    const v = setItemLook(l, at, { piece: 'machine', look: 'icon_only' })!;
    expect(slotItems(v, at[0])[at[1]]).toEqual({ piece: 'machine', look: 'icon_only' });
    expect(setItemLook(l, at, { piece: 'folder', look: 'icon_only' })).toBeNull();
    expect(setItemLook(l, at, { piece: 'machine', look: 'clock' })).toBeNull();
  });
});

describe('linhas acrescentadas', () => {
  it('voltam na ordem e o nome sobrevive a tirar a linha', () => {
    let l = defaultRowLayout(true).list;
    l = removeLine(l, 'line4');
    expect(pieces(slotItems(l, 'hidden'))).toEqual(expect.arrayContaining(['orphan', 'limit', 'loop']));
    l = addLine(l)!.view;
    l = addLine(l)!.view;
    expect(l.slots.map(([s]) => s)).toEqual(['line1', 'line2', 'line3', 'line4', 'line5', 'hidden']);
    l = removeLine(l, 'line4');
    const back = addLine(l)!;
    expect(back.line).toBe('line4');
    expect(back.view.slots.map(([s]) => s)).toEqual(['line1', 'line2', 'line3', 'line4', 'line5', 'hidden']);
    const named = edited(moveItem(back.view, ['line1', 0], ['line4', 0]));
    expect(slotItems(removeLine(named, 'line4'), 'line1')[0].piece).toBe('name');
  });

  it('as três de base não saem', () => {
    const l = defaultRowLayout(true).list;
    expect(removeLine(l, 'line3')).toBe(l);
  });
});

describe('altura', () => {
  it('cada uma no tamanho dela pula faixa vazia; todas iguais guardam a faixa', () => {
    const l = defaultRowLayout(true).list;
    const onlyName = (p: string) => p === 'name';
    expect(visibleLines(l, onlyName)).toEqual([['line1', [{ piece: 'name' }, { piece: 'spacer' }]]]);
    expect(visibleLines({ ...l, height: 'same' }, onlyName).map(([s, items]) => [s, items.length]))
      .toEqual([['line1', 2], ['line2', 0], ['line3', 0], ['line4', 0]]);
  });
});

describe('Completo e Compacto das abas', () => {
  it('Compacto guarda o de baixo e o Completo devolve, sem cópia em Ocultos', () => {
    let layout = defaultRowLayout(true);
    layout = { ...layout, tabs: edited(moveItem(layout.tabs, findPiece(layout.tabs, 'model')!, ['below', 0])) };
    const below = slotItems(layout.tabs, 'below');
    layout = tabsCompact(layout);
    expect(belowVisible(layout.tabs)).toBe(false);
    layout = tabsFull(layout);
    expect(slotItems(layout.tabs, 'below')).toEqual(below);
    expect(slotItems(layout.tabs, 'hidden').filter((i) => i.piece === 'folder')).toEqual([]);
  });

  it('ida e volta dá o desenho de sempre', () => {
    let layout = tabsCompact(defaultRowLayout(true));
    expect(rowLayoutLooksLike(layout, defaultRowLayout(false))).toBe(true);
    layout = tabsFull(layout);
    expect(rowLayoutLooksLike(layout, defaultRowLayout(true))).toBe(true);
    expect(rowLayoutTelemetry(layout, true, true).row_layout).toBe('default');
  });

  it('Completo sem guardado traz pasta, branch, sincronia e o sem terminal', () => {
    const layout = tabsFull(defaultRowLayout(false));
    expect(pieces(slotItems(layout.tabs, 'below'))).toEqual(['folder', 'branch', 'sync']);
    expect(pieces(slotItems(layout.tabs, 'main'))).toEqual(['name', 'no_terminal', 'spacer', 'review', 'questions']);
  });

  it('guardado lido é conferido: sem nome, sem repetição e até 4', () => {
    let layout = tabsCompact(defaultRowLayout(true));
    layout = { ...layout, tabsBelowSaved: ['name', 'engine', 'engine', 'model', 'plan', 'loop', 'limit', 'dirty'].map((piece) => ({ piece } as RowItem)) };
    layout = tabsFull(layout);
    expect(pieces(slotItems(layout.tabs, 'below'))).toEqual(['engine', 'model', 'plan', 'loop']);
    expect(pieces(slotItems(layout.tabs, 'main'))).toContain('name');
  });

  it('peça posta na linha principal durante o Compacto fica lá ao voltar ao Completo', () => {
    let layout = tabsCompact(defaultRowLayout(true));
    layout = { ...layout, tabs: edited(moveItem(layout.tabs, findPiece(layout.tabs, 'folder')!, ['main', 1])) };
    const reread = parseRowLayout(JSON.stringify(layout), true).layout;
    expect(findPiece(reread.tabs, 'folder')?.[0]).toBe('main');
    expect(pieces(slotItems(reread.tabs, 'below'))).toEqual(['branch', 'sync']);
  });

  it('sem terminal posto sob o nome volta sob o nome', () => {
    let layout = defaultRowLayout(true);
    layout = { ...layout, tabs: edited(moveItem(layout.tabs, findPiece(layout.tabs, 'no_terminal')!, ['below', 3])) };
    layout = tabsFull(tabsCompact(layout));
    expect(pieces(slotItems(layout.tabs, 'below'))).toEqual(['folder', 'branch', 'sync', 'no_terminal']);
    expect(pieces(slotItems(layout.tabs, 'main'))).not.toContain('no_terminal');
  });

  it('a preferência do tablet manda na faixa de baixo', () => {
    let layout = defaultRowLayout(false);
    layout = alignTabs(layout, true);
    expect(belowVisible(layout.tabs)).toBe(true);
    layout = alignTabs(layout, false);
    expect(belowVisible(layout.tabs)).toBe(false);
  });

  it('voltar ao padrão das abas respeita o Compacto', () => {
    let layout = tabsCompact(defaultRowLayout(true));
    layout = { ...layout, tabs: { ...layout.tabs, mark: 'none' } };
    expect(rowLayoutLooksLike(resetRowView(layout, 'tabs'), defaultRowLayout(false))).toBe(true);
  });
});

describe('leitura do guardado', () => {
  it('sem nada guardado é o padrão', () => {
    expect(parseRowLayout(null, true)).toEqual({ layout: defaultRowLayout(true), bad: false });
  });

  it('texto que não é JSON abre no padrão e avisa', () => {
    expect(parseRowLayout('{nao e json', false)).toEqual({ layout: defaultRowLayout(false), bad: true });
  });

  it('guardar e ler devolve o mesmo', () => {
    let layout = defaultRowLayout(true);
    layout = { ...layout, list: { ...edited(moveItem(layout.list, ['line3', 0], ['line2', 0])), height: 'same' } };
    layout = { ...layout, list: addLine(layout.list)!.view };
    expect(parseRowLayout(JSON.stringify(layout), true)).toEqual({ layout, bad: false });
  });

  it('linhas do grupo: guardado de antes e valor desconhecido abrem no padrão, sem perder o resto', () => {
    const custom = edited(moveItem(defaultRowLayout(true).list, ['line3', 0], ['line2', 0]));
    const { groupLines: _absent, ...before } = custom;
    const read = (list: unknown) => parseRowLayout(JSON.stringify({ version: 1, list }), true).layout.list;
    expect(read(before)).toEqual(custom);
    expect(read({ ...before, groupLines: 'zigzag' })).toEqual(custom);
    for (const groupLines of ['strip', 'none'] as const) expect(read({ ...before, groupLines })).toEqual({ ...custom, groupLines });
  });

  it('peça desconhecida sai, jeito desconhecido vira o primeiro e o resto volta a Ocultos', () => {
    const text = JSON.stringify({ list: { slots: [['line1', ['name', 'teleporte', { piece: 'time', look: 'clock' }, { piece: 'folder', look: 'x' }]], ['line2', []], ['line3', []], ['hidden', []]], mark: 'small' } });
    const l = parseRowLayout(text, true).layout.list;
    expect(slotItems(l, 'line1')).toEqual([{ piece: 'name' }, { piece: 'time', look: 'clock' }, { piece: 'folder', look: 'icon_and_name' }]);
    expect(l.mark).toBe('small');
    expect(slotItems(l, 'hidden').length).toBe(ROW_PIECES.length - 4);
  });

  it('faixa de outra vista não vale, e o nome continua à vista', () => {
    const text = JSON.stringify({ tabs: { slots: [['line1', ['no_terminal']], ['plate', ['name', 'engine', 'spacer', { piece: 'account', look: 'dot_only' }]]] } });
    const t = parseRowLayout(text, false).layout.tabs;
    expect(pieces(slotItems(t, 'main'))).toEqual(['name']);
    expect(slotItems(t, 'plate')).toEqual([{ piece: 'account', look: 'dot_only' }]);
    expect(pieces(slotItems(t, 'hidden'))).toEqual(expect.arrayContaining(['no_terminal', 'engine']));
  });

  it('faixa lotada à mão manda o excesso para Ocultos', () => {
    const text = JSON.stringify({ tabs: { slots: [['main', ['name', 'engine', 'diff', 'sync', 'model', 'plan', 'loop']]] } });
    const t = parseRowLayout(text, false).layout.tabs;
    expect(pieces(slotItems(t, 'main'))).toEqual(['name', 'engine', 'diff', 'sync', 'model', 'plan']);
    expect(pieces(slotItems(t, 'hidden'))).toEqual(expect.arrayContaining(['loop']));
  });
});

describe('telemetria', () => {
  it('no celular só a lista; no tablet as duas vistas, toda peça uma vez', () => {
    const phone = rowLayoutTelemetry(defaultRowLayout(true), true, false);
    expect(phone.row_layout).toBe('default');
    expect(phone.row_list_lines).toBe('four');
    expect(phone.row_list_loop).toBe('line4');
    expect(phone.row_list_cost).toBe('hidden');
    expect(Object.keys(phone).some((k) => k.startsWith('row_tabs_'))).toBe(false);
    const tablet = rowLayoutTelemetry(defaultRowLayout(false), false, true);
    expect(tablet.row_tabs_folder).toBe('hidden');
    expect(Object.keys(tablet).length).toBe(3 + 2 * (4 + ROW_PIECES.length - 2));
  });

  it('as linhas do grupo vão só pela lista e contam como escolha', () => {
    const layout = defaultRowLayout(true);
    const values = rowLayoutTelemetry({ ...layout, list: { ...layout.list, groupLines: 'none' } }, true, true);
    expect(values).toMatchObject({ row_layout: 'custom', row_list_group_lines: 'none' });
    expect(values).not.toHaveProperty('row_tabs_group_lines');
    expect(rowLayoutTelemetry(layout, true, false).row_list_group_lines).toBe('tree');
    expect(rowLayoutTelemetry({ ...layout, tabs: { ...layout.tabs, groupLines: 'none' } }, true, true).row_layout).toBe('default');
  });

  it('mudou a lista, sai custom', () => {
    const layout = defaultRowLayout(true);
    const changed = { ...layout, list: removeLine(layout.list, 'line4') };
    expect(rowLayoutTelemetry(changed, true, false)).toMatchObject({ row_layout: 'custom', row_list_lines: 'three', row_list_orphan: 'hidden' });
  });
});

describe('modelos da lista', () => {
  const custom = (): RowViewLayout => {
    const base = defaultRowLayout(true).list;
    const looked = setItemLook(base, findPiece(base, 'time')!, { piece: 'time', look: 'clock' })!;
    return { ...setItemLook(looked, findPiece(looked, 'folder')!, { piece: 'folder', look: 'icon_only' })!, mark: 'small', height: 'same', groupLines: 'none' };
  };

  it.each(ROW_PRESETS)('%s não perde peça, nem o jeito delas, nem a aparência', (preset) => {
    const before = custom();
    const after = applyRowPreset(before, preset);
    const all = after.slots.flatMap(([, items]) => items).filter((i) => i.piece !== 'spacer');
    expect(all.map((i) => i.piece).sort()).toEqual(ROW_PIECES.filter((p) => p !== 'spacer').slice().sort());
    expect(slotItems(after, findPiece(after, 'time')![0])).toContainEqual({ piece: 'time', look: 'clock' });
    expect(slotItems(after, findPiece(after, 'folder')![0])).toContainEqual({ piece: 'folder', look: 'icon_only' });
    expect([after.mark, after.state, after.ring, after.height, after.groupLines]).toEqual(['small', 'auto', true, 'same', 'none']);
    expect(activeRowPreset(after)).toBe(preset);
    expect(parseRowLayout(JSON.stringify({ ...defaultRowLayout(true), list: after }), true).layout.list).toEqual(after);
    // Entrar e sair de um modelo por outro também não perde nada.
    expect(activeRowPreset(applyRowPreset(applyRowPreset(after, 'full'), preset))).toBe(preset);
  });

  it('volta ao último desenho personalizado depois de dois modelos e de reabrir o aplicativo', () => {
    const original = addSpacer(custom(), 'line2');
    const full = applyRowPreset(applyRowPreset(original, 'lean'), 'full');
    const saved = parseRowLayout(JSON.stringify({ ...defaultRowLayout(true), list: full }), true).layout;
    const restored = applyRowPreset(saved.list, null);
    expect(restored.slots).toEqual(original.slots);
    expect(activeRowPreset(restored)).toBeNull();
    const edited = addSpacer(restored, 'line1');
    expect(applyRowPreset(applyRowPreset(edited, 'balanced'), null).slots).toEqual(edited.slots);
  });

  it('mantém as escolhas recentes de aparência ao recuperar as linhas', () => {
    const preset = applyRowPreset(custom(), 'lean');
    const changed = setItemLook(preset, findPiece(preset, 'folder')!, { piece: 'folder', look: 'name_only' })!;
    const restored = applyRowPreset({ ...changed, mark: 'none' }, null);
    expect(restored.mark).toBe('none');
    expect(slotItems(restored, findPiece(restored, 'folder')![0])).toContainEqual({ piece: 'folder', look: 'name_only' });
    const plain = defaultRowLayout(true).list;
    expect(applyRowPreset(plain, null)).toBe(plain);
  });

  it('as linhas de cada um; o que não aparece fica em Ocultos', () => {
    const lines = (preset: typeof ROW_PRESETS[number]) => applyRowPreset(custom(), preset).slots
      .filter(([slot]) => slot !== 'hidden').map(([slot, items]) => [slot, pieces(items).join(' ')]);
    expect(lines('lean')).toEqual([['line1', 'name badges spacer time'], ['line2', 'summary'], ['line3', '']]);
    expect(lines('balanced')).toEqual([['line1', 'name badges review questions spacer time'], ['line2', 'summary'], ['line3', 'machine branch sync diff']]);
    expect(lines('full')).toEqual([['line1', 'name no_terminal badges review questions spacer account time'], ['line2', 'summary'],
      ['line3', 'machine repo folder branch sync diff dirty'], ['line4', 'model context cost plan working_time waiting queue'],
      ['line5', 'group engine orphan children loop ports limit']]);
    expect(slotItems(applyRowPreset(custom(), 'full'), 'hidden')).toEqual([]);
  });

  it('nenhum modelo quando a pessoa mexeu numa peça; linha vazia e jeito não contam', () => {
    const balanced = applyRowPreset(custom(), 'balanced');
    expect(activeRowPreset(defaultRowLayout(true).list)).toBeNull();
    expect(activeRowPreset(addLine(balanced)!.view)).toBe('balanced');
    expect(activeRowPreset(edited(moveItem(balanced, findPiece(balanced, 'diff')!, ['hidden', 0])))).toBeNull();
    expect(activeRowPreset(edited(moveItem(balanced, findPiece(balanced, 'review')!, ['line1', 1])))).toBeNull();
  });
});

describe('dado da peça', () => {
  const s: SessionInfo = { name: 'a', state: 'working', provider: 'claude', queue_waiting: 2, plan_total: 4, plan_done: 1, git_dirty: 0 };
  it('lê os campos da lista', () => {
    const ctx = { multi: false, children: 0 };
    expect(pieceHasData('queue', s, ctx)).toBe(true);
    expect(pieceHasData('plan', s, ctx)).toBe(true);
    expect(pieceHasData('dirty', s, ctx)).toBe(false);
    expect(pieceHasData('working_time', s, ctx)).toBe(true);
    expect(pieceHasData('working_time', { ...s, limited: true }, ctx)).toBe(false);
    expect(pieceHasData('machine', s, ctx)).toBe(false);
    expect(pieceHasData('machine', s, { ...ctx, multi: true })).toBe(true);
    expect(pieceHasData('children', s, { ...ctx, children: 2 })).toBe(true);
  });

  it('segue o que a linha desenha', () => {
    const ctx = { multi: false, children: 0 };
    expect(pieceHasData('waiting', { ...s, pending_questions: 1 }, ctx)).toBe(true);
    expect(pieceHasData('working_time', { ...s, pending_questions: 1 }, ctx)).toBe(false);
    expect(pieceHasData('folder', { ...s, name: 'repo', cwd: '/x/repo' }, ctx)).toBe(false);
    expect(pieceHasData('folder', { ...s, cwd: '/x/repo' }, ctx)).toBe(true);
    expect(pieceHasData('branch', { ...s, worktree: true, cwd: '/x/repo-wt', branch: null }, ctx)).toBe(true);
    expect(pieceHasData('badges', { ...s, shared: true }, ctx)).toBe(false);
    expect(pieceHasData('summary', { ...s, state: 'idle', label: 'antigo' }, ctx)).toBe(false);
  });
});
