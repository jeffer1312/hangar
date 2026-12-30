// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import type { PairExternal } from '@hangar/core';
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const state = vi.hoisted(() => ({ rows: [] as unknown[], dismiss: null as null | (() => void) }));
vi.mock('../../stores/sessions', () => ({ useSessions: (pick: (s: { rows: unknown[] }) => unknown) => pick({ rows: state.rows }) }));
vi.mock('../../stores/servers', () => ({ useServers: { getState: () => ({ servers: [{ id: 's1' }] }) } }));
// A folha fechada continua desenhada, como a nativa durante a animação de fechar.
vi.mock('../../ui/Sheet', () => ({
  Sheet: ({ open, onDismiss, children }: { open: boolean; onDismiss: () => void; children: ReactNode }) => {
    state.dismiss = onDismiss;
    return createElement('div', { 'data-sheet': open ? 'open' : 'closed' }, children);
  },
}));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn() } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../tour/TourAnchor', () => ({ useTourAnchor: () => ({ ref: () => {}, onLayout: () => {} }) }));
vi.mock('./PairInviteSheet', () => ({ LevelChoice: () => null }));
vi.mock('./PairPersonPhoto', () => ({
  PairPersonPhoto: ({ person }: { person: { account: string } }) => createElement('span', { 'data-photo': person.account }),
}));
import { PairAccessChips, PairAccessRequestBanner, PairGuestCard } from './PairAccess';

const roots: Root[] = [];
afterEach(() => { for (const r of roots.splice(0)) act(() => r.unmount()); });

const ana = { account: 'ana', display_name: 'Ana Souza', org_slug: 'acme' };
const bia = { account: 'bia', display_name: '', org_slug: 'acme' };
const pair = (alias: string, over: Partial<PairExternal> = {}): PairExternal =>
  ({ alias, owner: `maquina-${alias}`, session: `sessao-${alias}`, address: '', level: 'view', pending: false, ...over });

async function render(pairs: PairExternal[]) {
  state.rows = [{ serverId: 's1', name: 'api', pair_externals: pairs }];
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  await act(async () => { root.render(createElement(PairAccessChips, { serverId: 's1', name: 'api' })); });
  return el;
}
// A lista de sessões mudou: o mesmo componente desenha de novo com as linhas novas.
async function update(pairs: PairExternal[]) {
  state.rows = [{ serverId: 's1', name: 'api', pair_externals: pairs }];
  const root = roots[roots.length - 1];
  await act(async () => { root.render(createElement(PairAccessChips, { serverId: 's1', name: 'api' })); });
}
const sheetState = (el: HTMLElement) => el.querySelector('[data-sheet]')?.getAttribute('data-sheet') ?? null;
const openPeople = (el: HTMLElement) => act(async () => {
  (el.querySelector(`[aria-label="${m.pair_people_title()}"]`) as HTMLElement).click();
});
const photos = (el: HTMLElement) => [...el.querySelectorAll('[data-photo]')].map((x) => x.getAttribute('data-photo'));
const view = m.pair_level_view();

describe('par fora do ar', () => {
  const mount = async (el: ReturnType<typeof createElement>) => {
    const box = document.createElement('div');
    const root = createRoot(box);
    roots.push(root);
    await act(async () => { root.render(el); });
    return box;
  };

  it('na sessão própria, o selo e o cartão dizem quem está fora do ar e por quê', async () => {
    const chips = await render([pair('casa', { person: ana, down: 'certificate' })]);
    expect(chips.textContent).toContain(`Ana Souza · ${m.pair_down_badge()}`);
    const card = await mount(createElement(PairAccessRequestBanner, { serverId: 's1', name: 'api' }));
    expect(card.textContent).toContain(m.pair_down_title({ dono: 'Ana Souza' }));
    expect(card.textContent).toContain(m.pair_down_certificate());
  });

  it('na sessão de fora, o cartão toma o lugar do pedido de acesso', async () => {
    state.rows = [
      { serverId: 's1', name: 'api', pair_externals: [pair('casa', { down: 'offline' })] },
      { serverId: 'fora', name: 'sessao-casa', guest_kind: 'pair', outside: { alias: 'casa', owner: 'maquina-casa', localServerId: 's1', localSession: 'api' } },
    ];
    const card = await mount(createElement(PairGuestCard, { serverId: 'fora', name: 'sessao-casa', fallback: null }));
    expect(card.textContent).toContain(m.pair_down_offline());
    expect(card.textContent).not.toContain(m.pair_access_ask());
  });
});

describe('PairAccessChips', () => {
  it('sem pessoa da empresa, o selo continua com o nome de sempre e sem foto', async () => {
    const el = await render([pair('casa')]);
    expect(el.textContent).toContain(`maquina-casa · ${view}`);
    expect(photos(el)).toEqual([]);
  });

  it('uma pessoa: o nome dela (ou a conta) e a foto no selo', async () => {
    const el = await render([pair('casa', { person: ana })]);
    expect(el.textContent).toContain(`Ana Souza · ${view}`);
    expect(el.textContent).not.toContain('maquina-casa');
    expect(photos(el)).toEqual(['ana']);
    expect((await render([pair('lab', { person: bia })])).textContent).toContain(`bia · ${view}`);
  });

  it('várias pessoas: um selo com as fotos lado a lado e a lista completa ao tocar', async () => {
    const el = await render([pair('casa', { person: ana }), pair('lab', { person: bia, level: 'full' }), pair('velha')]);
    expect(el.textContent).toContain(m.pair_people_count({ n: '2' }));
    expect(el.textContent).toContain(`maquina-velha · ${view}`);
    expect(photos(el)).toEqual(['ana', 'bia']);
    await act(async () => { (el.querySelector(`[aria-label="${m.pair_people_title()}"]`) as HTMLElement).click(); });
    expect(el.textContent).toContain(`sessao-casa · ${view}`);
    expect(el.textContent).toContain(`sessao-lab · ${m.pair_level_full()}`);
    await act(async () => { (el.querySelector(`[aria-label="${m.pair_access_title({ dono: 'bia' })}"]`) as HTMLElement).click(); });
    expect(el.textContent).toContain(m.pair_access_applies_now({ dono: 'bia' }));
  });

  it('dispensar a lista fecha a folha ainda com a lista, sem passar pela de nível', async () => {
    const el = await render([pair('casa', { person: ana }), pair('lab', { person: bia })]);
    await openPeople(el);
    expect(sheetState(el)).toBe('open');
    await act(async () => { state.dismiss?.(); });
    expect(sheetState(el)).toBe('closed');
    expect(el.textContent).toContain(`sessao-casa · ${view}`);
    expect(el.textContent).not.toContain(m.pair_access_applies_now({ dono: '' }));
  });

  it('com a lista aberta, menos de duas pessoas fecha a folha sem esvaziá-la', async () => {
    const el = await render([pair('casa', { person: ana }), pair('lab', { person: bia })]);
    await openPeople(el);
    await update([pair('casa', { person: ana })]);
    expect(sheetState(el)).toBe('closed');
    expect(el.textContent).toContain(`sessao-lab · ${view}`);
  });
});
