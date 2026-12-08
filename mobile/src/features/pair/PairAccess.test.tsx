// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import type { PairExternal } from '@hangar/core';
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const state = vi.hoisted(() => ({ rows: [] as unknown[] }));
vi.mock('../../stores/sessions', () => ({ useSessions: (pick: (s: { rows: unknown[] }) => unknown) => pick({ rows: state.rows }) }));
vi.mock('../../stores/servers', () => ({ useServers: { getState: () => ({ servers: [{ id: 's1' }] }) } }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ open, children }: { open: boolean; children: ReactNode }) => (open ? createElement('div', null, children) : null) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn() } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../tour/TourAnchor', () => ({ useTourAnchor: () => ({ ref: () => {}, onLayout: () => {} }) }));
vi.mock('./PairInviteSheet', () => ({ LevelChoice: () => null }));
vi.mock('./PairPersonPhoto', () => ({
  PairPersonPhoto: ({ person }: { person: { account: string } }) => createElement('span', { 'data-photo': person.account }),
}));
import { PairAccessChips } from './PairAccess';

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
const photos = (el: HTMLElement) => [...el.querySelectorAll('[data-photo]')].map((x) => x.getAttribute('data-photo'));
const view = m.pair_level_view();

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
});
