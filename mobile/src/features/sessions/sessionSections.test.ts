import { describe, expect, it } from 'vitest';
import { groupGlobal, type AggSession } from '@hangar/core';
import { buildSessionSections, groupLineOf, groupLooks, HIDDEN_SECTION_ID, hideLinkedChildren, sectionBlocks, WAITING_SECTION_ID, withoutHiddenChildren } from './sessionSections';
import { orderRanks } from './manualOrder';
import * as m from '@hangar/core/src/paraglide/messages';

const nb = { serverId: 'nb', serverLabel: 'notebook', serverColor: '#000' };
const vm = { serverId: 'vm', serverLabel: 'delphi', serverColor: '#111' };
const ids = new Map([['nb', 'lab'], ['vm', 'vm']]);
const fed = (name: string, at: typeof nb, state: AggSession['state'], last_activity: number) => ({
  ...at, name, state, last_activity, pair_gid: 'g1', pair_owner: 'lab', pair_task: 'ABC-1 bulas',
  pair_peers: ['lab::ABC-1-coord', 'lab::ABC-1-proxy', 'vm::ABC-1-app', 'vm::abc2-app'].filter((p) => !p.endsWith(`::${name}`)),
}) as AggSession;

const rows = [
  { ...nb, name: 'solta', state: 'idle', last_activity: 50 } as AggSession,
  fed('ABC-1-coord', nb, 'idle', 40),
  fed('ABC-1-proxy', nb, 'working', 30),
  { ...vm, name: 'outra', state: 'idle', last_activity: 20 } as AggSession,
  fed('ABC-1-app', vm, 'idle', 10),
  fed('abc2-app', vm, 'idle', 5),
];
const key = (r: AggSession) => `${r.serverId}::${r.name}`;

describe('opções em letras na resposta final', () => {
  it('a sessão parada com opções vai para Aguardando você, sem mudar o estado dela', () => {
    const list = [
      { ...nb, name: 'parada', state: 'idle', last_activity: 1 } as AggSession,
      { ...nb, name: 'opcoes', state: 'idle', awaiting_reply: true, last_activity: 2 } as AggSession,
      { ...vm, name: 'pergunta', state: 'awaiting_input', last_activity: 3 } as AggSession,
    ];
    const sections = buildSessionSections(list, 'collapsed', 'none', '', new Set());
    const waiting = sections.find((s) => s.id === 'state:awaiting_input');
    expect(waiting?.data.map(key)).toEqual(['nb::opcoes', 'vm::pergunta']);
    expect(waiting?.data[0].state).toBe('idle');
    expect(sections.filter((s) => s.id !== 'state:awaiting_input').flatMap((s) => s.data.map(key))).toEqual(['nb::parada']);
  });
});

describe('grupo entre máquinas na lista', () => {
  for (const mode of ['server', 'none', 'project'] as const) {
    it(`modo ${mode}: um bloco só com os 4, na posição do primeiro membro`, () => {
      const sections = buildSessionSections(rows, 'collapsed', mode, '', new Set(), undefined, groupGlobal(rows, ids));
      const flat = sections.flatMap((s) => s.data.map(key));
      const members = flat.filter((k) => k.includes('ABC-1') || k.includes('abc2'));
      expect(members).toHaveLength(4);
      const start = flat.indexOf(members[0]);
      // contíguos e todos na mesma seção
      expect(flat.slice(start, start + 4)).toEqual(members);
      expect(sections.filter((s) => s.data.some((r) => members.includes(key(r))))).toHaveLength(1);
      // o primeiro membro na ordem da lista é o que estava trabalhando (seção do topo)
      expect(members[0]).toBe('nb::ABC-1-proxy');
      const head = sections.find((s) => s.heads.has(members[0]))!.heads.get(members[0]);
      expect(head).toMatchObject({ label: 'ABC-1 bulas', machines: 2, size: 4, collapsed: false });
    });
  }

  it('membro morto não conta: nem bloco de 1, nem máquina a mais', () => {
    const withDead = [fed('ABC-1-coord', nb, 'idle', 40), fed('ABC-1-app', vm, 'dead', 10)];
    const one = buildSessionSections(withDead, 'collapsed', 'none', '', new Set(), undefined, groupGlobal(withDead, ids));
    expect(one.every((s) => s.heads.size === 0)).toBe(true);
    const three = [...withDead, fed('ABC-1-proxy', nb, 'idle', 30)];
    const sections = buildSessionSections(three, 'collapsed', 'none', '', new Set(), undefined, groupGlobal(three, ids));
    expect([...sections[0].heads.values()]).toMatchObject([{ label: 'ABC-1 bulas', machines: 1, size: 2 }]);
  });

  it('recolhido, o bloco fica só com o cabeçalho e conta quem espera resposta', () => {
    const asking = rows.map((r) => r.name === 'ABC-1-app' ? { ...r, state: 'awaiting_input' } as AggSession : r);
    const groups = groupGlobal(asking, ids);
    const open = buildSessionSections(asking, 'collapsed', 'server', '', new Set(), undefined, groups);
    const head = [...open[0].heads.values()][0];
    const closed = buildSessionSections(asking, 'collapsed', 'server', '', new Set([head.id]), undefined, groups);
    const flat = closed.flatMap((s) => s.data.map(key));
    // quem espera está no topo; do bloco recolhido fica só quem carrega o cabeçalho
    expect(flat.filter((k) => /ABC-1|abc2/.test(k))).toEqual(['vm::ABC-1-app', 'nb::ABC-1-proxy']);
    expect(closed.reduce((n, s) => n + s.total, 0)).toBe(rows.length);
    expect(flat).toEqual(expect.arrayContaining(['nb::solta', 'vm::outra']));
    const searching = buildSessionSections(asking, 'collapsed', 'server', 'abc2', new Set([head.id]), undefined, groups);
    expect(searching.flatMap((s) => s.data.map(key))).toContain('vm::abc2-app');
    expect([...closed[0].heads.values()]).toMatchObject([{ id: head.id, collapsed: true, size: 4, awaiting: 1 }]);
  });

  it('a busca que acha um membro traz o bloco inteiro', () => {
    const sections = buildSessionSections(rows, 'collapsed', 'server', '1-app', new Set(), undefined, groupGlobal(rows, ids));
    expect(sections.flatMap((s) => s.data.map(key)).filter((k) => /ABC-1|abc2/.test(k))).toHaveLength(4);
  });
});

describe('quem espera sobe para o topo', () => {
  const manual = orderRanks(['nb::solta', 'nb::ABC-1-coord', 'vm::outra', 'nb::ABC-1-proxy', 'vm::ABC-1-app', 'vm::abc2-app']);
  const asking = (...names: string[]) => rows.map((r) => (names.includes(r.name) ? { ...r, state: 'awaiting_input' } as AggSession : r));
  const build = (list: AggSession[], onTop: boolean, order: ReadonlyMap<string, number> | null = manual, mode: 'none' | 'project' = 'none') =>
    buildSessionSections(list, 'collapsed', mode, '', new Set(), undefined, groupGlobal(list, ids), undefined, ids, undefined, order, onTop);
  const shape = (sections: ReturnType<typeof build>) => sections.map((s) => [s.id, s.data.map(key)]);

  it('na ordem manual sai do bloco com o código do grupo, e ninguém mais muda de lugar', () => {
    const inPlace = ['nb::solta', 'nb::ABC-1-coord', 'nb::ABC-1-proxy', 'vm::ABC-1-app', 'vm::abc2-app', 'vm::outra'];
    expect(shape(build(rows, true))).toEqual([['todas', inPlace]]);
    // o primeiro do bloco sobe: o bloco continua no lugar que era dele
    const list = asking('ABC-1-coord');
    const sections = build(list, true);
    expect(shape(sections)).toEqual([[WAITING_SECTION_ID, ['nb::ABC-1-coord']], ['todas', inPlace.filter((k) => k !== 'nb::ABC-1-coord')]]);
    expect(sections[0].liftedCodes.get('nb::ABC-1-coord')).toBe('ABC-1');
    expect(sections[0].rowGroups.has('nb::ABC-1-coord')).toBe(false);
    expect(sections[1].heads.get('nb::ABC-1-proxy')).toMatchObject({ size: 4, awaiting: 1 });
    expect(shape(build(rows, true))).toEqual(shape(build(rows, false)));
  });

  it('desligada, fica no lugar nas duas ordens, também quem perguntou no meio do turno', () => {
    expect(shape(build(asking('ABC-1-coord'), false))).toEqual(shape(build(rows, false)));
    const list = [
      { ...nb, name: 'a-parada', state: 'idle', last_activity: 1 }, { ...nb, name: 'b-pergunta', state: 'awaiting_input', last_activity: 1 },
      { ...nb, name: 'c-trabalha', state: 'working', last_activity: 1 }, { ...nb, name: 'd-opcoes', state: 'idle', awaiting_reply: true, last_activity: 1 },
    ] as AggSession[];
    expect(shape(build(list, false, null))).toEqual([['state:working', ['nb::b-pergunta', 'nb::c-trabalha']], ['todas', ['nb::a-parada', 'nb::d-opcoes']]]);
    expect(shape(build(list, true, null))).toEqual([[WAITING_SECTION_ID, ['nb::b-pergunta', 'nb::d-opcoes']], ['state:working', ['nb::c-trabalha']], ['todas', ['nb::a-parada']]]);
  });

  it('por projeto, subir a primeira do projeto não troca os projetos de lugar', () => {
    const list = (state: AggSession['state']) => [
      { ...nb, name: 'a', cwd: '/p/zeta', state: 'idle', awaiting_reply: state === 'awaiting_input', last_activity: 1 },
      { ...nb, name: 'c', cwd: '/p/zeta', state: 'idle', last_activity: 1 }, { ...nb, name: 'b', cwd: '/p/alfa', state: 'idle', last_activity: 1 },
    ] as AggSession[];
    const labels = (sections: ReturnType<typeof build>) => sections.filter((s) => s.id !== WAITING_SECTION_ID).map((s) => s.label);
    expect(labels(build(list('awaiting_input'), true, null, 'project'))).toEqual(labels(build(list('idle'), true, null, 'project')));
  });

  it('grupo inteiro esperando some do lugar dele; o total da seção não conta quem subiu', () => {
    const all = build(asking('ABC-1-coord', 'ABC-1-proxy', 'ABC-1-app', 'abc2-app'), true);
    expect(all.flatMap((s) => [...s.heads.values()])).toEqual([]);
    const list = asking('ABC-1-app');
    const id = [...build(list, true)[1].heads.values()][0].id;
    const closed = buildSessionSections(list, 'collapsed', 'none', '', new Set([id]), undefined, groupGlobal(list, ids), undefined, ids, undefined, manual, true);
    expect(closed.map((s) => s.total)).toEqual([1, 5]);
  });

  it('subir não é um lugar na ordem: os blocos são os mesmos com e sem quem subiu do grupo', () => {
    const list = asking('ABC-1-coord');
    expect(sectionBlocks(build(list, true))).toEqual(sectionBlocks(build(list, false)));
    expect(sectionBlocks(build(asking('solta'), true)).flat(2)).not.toContain('nb::solta');
  });

  it('linha do grupo: desce por todos, fecha no último e passa ao lado da sessão de fora', () => {
    const guest = { ...nb, serverId: 'fora', name: 'convidada', state: 'idle', last_activity: 1,
      outside: { localServerId: 'nb', localSession: 'ABC-1-proxy', owner: 'ana', alias: 'ana' } } as unknown as AggSession;
    const lines = (list: AggSession[]) => {
      const section = build(list, true).at(-1)!;
      return section.data.map((r, i) => [r.name, groupLineOf(section, i)?.line ?? null]);
    };
    expect(lines([...rows, guest])).toEqual([['solta', null], ['ABC-1-coord', 'member'], ['ABC-1-proxy', 'member'], ['convidada', 'through'],
      ['ABC-1-app', 'member'], ['abc2-app', 'last'], ['outra', null]]);
    // o último subiu: quem ficou por último fecha a linha
    expect(lines(asking('abc2-app')).slice(1, 4)).toEqual([['ABC-1-coord', 'member'], ['ABC-1-proxy', 'member'], ['ABC-1-app', 'last']]);
    // a de fora abaixo da última não puxa a linha
    const below = { ...guest, outside: { ...guest.outside!, localServerId: 'vm', localSession: 'abc2-app' } } as AggSession;
    expect(lines([...rows, below]).slice(4, 6)).toEqual([['abc2-app', 'last'], ['convidada', null]]);
  });
});

describe('sessões ocultas', () => {
  const hiddenRows = [
    { ...nb, name: 'visivel', state: 'idle', last_activity: 50 } as AggSession,
    { ...nb, name: 'oculta-nb', state: 'idle', last_activity: 40, hidden_from_list: true } as AggSession,
    { ...vm, name: 'oculta-vm', state: 'working', last_activity: 30, hidden_from_list: true } as AggSession,
    { ...vm, name: 'morta', state: 'dead', last_activity: 20, hidden_from_list: true } as AggSession,
    // de outra pessoa, ancorada na oculta: vai junto com ela
    { ...nb, serverId: 'fora', name: 'convidada', state: 'idle', last_activity: 10,
      outside: { localServerId: 'nb', localSession: 'oculta-nb', owner: 'ana', alias: 'ana' } } as unknown as AggSession,
  ];
  const keys = (sections: ReturnType<typeof buildSessionSections>) => sections.flatMap((s) => s.data.map(key));

  it('lista: seção "Ocultas (N)" no fim, recolhida, juntando as máquinas e sem a morta', () => {
    const closed = buildSessionSections(hiddenRows, 'collapsed', 'server', '', new Set());
    const last = closed[closed.length - 1];
    expect(last).toMatchObject({ id: HIDDEN_SECTION_ID, label: m.session_hidden_group({ n: 3 }), total: 3, collapsed: true, data: [] });
    expect(keys(closed)).toEqual(['nb::visivel']);
    const open = buildSessionSections(hiddenRows, 'expanded', 'server', '', new Set());
    // trabalhando não sobe ao topo: a oculta fica na seção dela
    expect(open.map((s) => s.id)).toEqual(['nb', HIDDEN_SECTION_ID]);
    expect(open[1].data.map(key)).toEqual(['nb::oculta-nb', 'fora::convidada', 'vm::oculta-vm']);
  });

  it('lista: buscando, a seção abre só com as que casam; sem oculta, não aparece', () => {
    const found = buildSessionSections(hiddenRows, 'collapsed', 'server', 'oculta-vm', new Set());
    expect(found.map((s) => s.id)).toEqual([HIDDEN_SECTION_ID]);
    expect(found[0]).toMatchObject({ collapsed: false, total: 1 });
    expect(buildSessionSections(rows, 'collapsed', 'server', '', new Set()).some((s) => s.id === HIDDEN_SECTION_ID)).toBe(false);
  });

  it('barra do tablet: as ocultas e a de fora ancorada nelas somem', () => {
    const sections = buildSessionSections(hiddenRows, 'exclude', 'none', '', new Set());
    expect(keys(sections)).toEqual(['nb::visivel']);
  });

  it('seletor: a aberta fica no lugar mesmo oculta, e as outras ocultas vão para "Ocultas"', () => {
    const sections = buildSessionSections(hiddenRows, 'expanded', 'server', '', new Set(), undefined, [], 'vm::oculta-vm');
    expect(sections.find((s) => s.id === 'state:working')?.data.map(key)).toEqual(['vm::oculta-vm']);
    expect(sections.find((s) => s.id === HIDDEN_SECTION_ID)?.data.map(key)).not.toContain('vm::oculta-vm');
  });

  it('seletor: a de fora aberta fica no lugar mesmo com a sessão do par oculta', () => {
    const sections = buildSessionSections(hiddenRows, 'collapsed', 'server', '', new Set(), undefined, [], 'fora::convidada');
    expect(keys(sections.filter((s) => s.id !== HIDDEN_SECTION_ID))).toEqual(expect.arrayContaining(['nb::oculta-nb', 'fora::convidada']));
  });

  it('seletor: com a oculta aberta, as de fora presas a ela ficam junto, sem "Ocultas" vazia', () => {
    const irma = { ...hiddenRows[4], name: 'convidada-2' } as AggSession;
    for (const keep of ['nb::oculta-nb', 'fora::convidada']) {
      const sections = buildSessionSections([...hiddenRows, irma], 'expanded', 'server', '', new Set(), undefined, [], keep);
      expect(keys(sections.filter((s) => s.id !== HIDDEN_SECTION_ID))).toEqual(expect.arrayContaining(['nb::oculta-nb', 'fora::convidada', 'fora::convidada-2']));
      expect(sections.find((s) => s.id === HIDDEN_SECTION_ID)?.data.map(key)).toEqual(['vm::oculta-vm']);
    }
  });
});

describe('sessão caída pelo sistema', () => {
  it('fica na lista fora do topo; outra morta sai', () => {
    const fallen = [
      { ...nb, name: 'viva', state: 'working', last_activity: 30 } as AggSession,
      { ...nb, name: 'sem-memoria', state: 'dead', problema: 'terminal_out_of_memory', last_activity: 20 } as AggSession,
      { ...nb, name: 'caiu', state: 'dead', problema: 'terminal_died', last_activity: 15 } as AggSession,
      { ...nb, name: 'headless', state: 'dead', problema: 'headless_processo_caiu', last_activity: 10 } as AggSession,
      { ...nb, name: 'morta', state: 'dead', last_activity: 5 } as AggSession,
    ];
    const sections = buildSessionSections(fallen, 'collapsed', 'none', '', new Set());
    const flat = sections.flatMap((s) => s.data.map(key));
    expect(flat).toEqual(expect.arrayContaining(['nb::viva', 'nb::sem-memoria', 'nb::caiu']));
    expect(flat).not.toContain('nb::headless');
    expect(flat).not.toContain('nb::morta');
    expect(sections.find((s) => s.id === 'state:working')?.data.map(key)).toEqual(['nb::viva']);
    expect(sections.some((s) => s.id === 'state:awaiting_input')).toBe(false);
  });
});

describe('aparência do bloco do grupo', () => {
  const tagged = rows.map((r) => r.serverId === 'nb' && r.pair_gid ? { ...r, pair_tag: { label: 'bulas', color: 'pink' as const } } : r);
  const build = (collapsed = new Set<string>()) =>
    buildSessionSections(tagged, 'collapsed', 'none', '', collapsed, undefined, groupGlobal(tagged, ids), undefined, ids);

  it('o cabeçalho leva gid, etiqueta da dona, código da tarefa e o estado de cada membro', () => {
    const head = build().flatMap((s) => [...s.heads.values()])[0];
    expect(head).toMatchObject({ gid: 'g1', tag: { label: 'bulas', color: 'pink' }, code: 'ABC-1' });
    expect(head.members.map((r) => r.state)).toEqual(['working', 'idle', 'idle', 'idle']);
  });

  it('cada membro sabe o grupo dele e só o último fecha a faixa', () => {
    const sections = build();
    const members = sections.flatMap((s) => s.data).filter((r) => r.pair_gid);
    const marks = members.map((r) => sections[0].rowGroups.get(key(r)));
    expect(marks.every((g) => g?.head.gid === 'g1')).toBe(true);
    expect(marks.map((g) => g?.last)).toEqual([false, false, false, true]);
    expect(sections[0].rowGroups.has('nb::solta')).toBe(false);
  });

  it('recolhido, o estado de todos os membros continua no cabeçalho', () => {
    const head = build(new Set(['pair:fed:lab/g1'])).flatMap((s) => [...s.heads.values()])[0];
    expect(head).toMatchObject({ collapsed: true });
    expect(head.members.map((r) => r.state)).toEqual(['working', 'idle', 'idle', 'idle']);
  });

  it('groupLooks: um objeto por grupo, com as linhas dele; o bloco usa a mesma aparência', () => {
    const groups = groupGlobal(tagged, ids);
    const looks = groupLooks(tagged, groups, ids);
    const group = looks.get(key(tagged.find((r) => r.pair_gid)!));
    expect(group).toMatchObject({ gid: 'g1', tag: { label: 'bulas', color: 'pink' }, code: 'ABC-1' });
    expect(group?.members.every((r) => looks.get(key(r)) === group)).toBe(true);
    expect(looks.has('nb::solta')).toBe(false);
    const shared = buildSessionSections(tagged, 'collapsed', 'none', '', new Set(), undefined, groups, undefined, ids, looks)
      .flatMap((s) => [...s.heads.values()])[0];
    expect(shared).toMatchObject({ gid: group?.gid, tag: group?.tag, code: group?.code });
  });

  it('groupLooks: dona oculta ou morta não dá a etiqueta, como no seletor', () => {
    // as duas do notebook são da dona; só as da VM ficam na lista
    const ownerGone = rows.map((r) => !r.pair_gid ? r
      : r.name === 'ABC-1-coord' ? { ...r, state: 'dead', pair_tag: { label: 'bulas', color: 'pink' as const } }
      : r.name === 'ABC-1-proxy' ? { ...r, hidden_from_list: true, pair_tag: { label: 'bulas', color: 'pink' as const } }
      : { ...r, pair_tag: { label: 'velha', color: 'blue' as const } }) as AggSession[];
    const groups = groupGlobal(ownerGone, ids);
    const looks = groupLooks(ownerGone, groups, ids);
    const picker = buildSessionSections(ownerGone, 'collapsed', 'server', '', new Set(), undefined, groups, undefined, ids)
      .flatMap((s) => [...s.heads.values()])[0];
    expect(picker.tag).toEqual({ label: 'velha', color: 'blue' });
    const group = looks.get('vm::ABC-1-app');
    expect(group?.tag).toEqual(picker.tag);
    expect(group?.members.map(key)).toEqual(['vm::ABC-1-app', 'vm::abc2-app']);
    expect(looks.has('nb::ABC-1-coord')).toBe(false);
    expect(looks.has('nb::ABC-1-proxy')).toBe(false);
  });
});

describe('filhas escondidas pela opção do Beta', () => {
  const list = [
    { ...nb, name: 'mae', state: 'idle', last_activity: 3 },
    { ...nb, name: 'filha', state: 'working', linked_by: 'mae', last_activity: 2 },
    { ...vm, name: 'xara', state: 'idle', linked_by: 'mae', last_activity: 1 },
  ] as AggSession[];
  const build = (rows: AggSession[], search = '', keep?: string) => {
    const sections = buildSessionSections(rows, 'expanded', 'none', search, new Set(), undefined, [], keep);
    const names = (hidden: boolean) => sections.filter((s) => (s.id === HIDDEN_SECTION_ID) === hidden).flatMap((s) => s.data.map(key));
    return { shown: names(false), hidden: names(true) };
  };

  it('a filha vai para Ocultas; a de mãe ausente naquela máquina fica à vista', () => {
    expect(build(hideLinkedChildren(list, true))).toEqual({ shown: ['nb::mae', 'vm::xara'], hidden: ['nb::filha'] });
    expect(build(hideLinkedChildren(list, false)).hidden).toEqual([]);
  });

  it('a filha que espera a pessoa fica à vista', () => {
    const with_ = (extra: Partial<AggSession>) => build(hideLinkedChildren(list.map((r) => (r.name === 'filha' ? { ...r, ...extra } : r)), true)).shown;
    expect(with_({ state: 'awaiting_input' })).toContain('nb::filha');
    expect(with_({ pending_questions: 1 })).toContain('nb::filha');
    expect(with_({ owner_ask: { reason: 'senha', at: 1 } })).toContain('nb::filha');
  });

  it('a filha aberta em outra máquina acha a mãe pelo nome da máquina', () => {
    const rows = list.map((r) => (r.name === 'xara' ? { ...r, linked_by: 'notebook::mae' } : r));
    expect(build(hideLinkedChildren(rows, true, new Map([['nb', 'notebook']]))).hidden.sort()).toEqual(['nb::filha', 'vm::xara']);
  });

  it('a ordem gravada parte das linhas sem a opção', () => {
    expect(withoutHiddenChildren(hideLinkedChildren(list, true))).toMatchObject(list);
  });

  it('a busca acha a filha e a conversa aberta continua no lugar dela', () => {
    expect(build(hideLinkedChildren(list, true), 'filha').hidden).toEqual(['nb::filha']);
    expect(build(hideLinkedChildren(list, true), '', 'nb::filha').shown).toContain('nb::filha');
  });

  it('devolve a mesma lista para as mesmas linhas, como o seletor do store exige', () => {
    expect(hideLinkedChildren(list, true)).toBe(hideLinkedChildren(list, true));
  });
});
