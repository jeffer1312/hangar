// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import type { CotaContaResumo } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { AccountMenu, accountQuota } from './AccountMenu';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const NOW = 1_800_000_000;
const quota = (estado: CotaContaResumo['estado'], ...janelas: [string, number, boolean?][]): CotaContaResumo =>
  ({ id: 'x', estado, janelas: janelas.map(([rotulo, pct, por_modelo]) => ({ rotulo, pct, por_modelo })) } as CotaContaResumo);

it('o anel usa a semana da conta, e a linha guarda todas as janelas', () => {
  const read = accountQuota(quota('lida', ['5h', 7], ['Fable 7d', 80, true], ['7d', 22]), NOW);
  expect(read.week).toBe(22);
  expect(read.quota).toContain('5h 7%');
  expect(read.quota).toContain('Fable 7d 80%');
  expect(accountQuota(quota('expirada', ['7d', 22]), NOW)).toEqual({ quota: '', week: null });
  expect(accountQuota(undefined, NOW)).toEqual({ quota: '', week: null });
});

it('a semana que já renovou vale zero, pelo relógio de quem chama', () => {
  const read = { id: 'x', estado: 'lida', janelas: [{ rotulo: '7d', pct: 97, reset_ts: NOW }] } as CotaContaResumo;
  expect(accountQuota(read, NOW - 60).week).toBe(97);
  expect(accountQuota(read, NOW + 60).week).toBe(0);
});

it('a cor de aviso só entra acima de 80%', async () => {
  const el = document.createElement('div');
  await act(async () => { createRoot(el).render(createElement(AccountMenu, { provider: 'claude', onPick: () => {},
    accounts: [10, 80, 81, 95].map((week) => ({ id: String(week), title: String(week), on: false, quota: '', week })) })); });
  const [low, edge, above, high] = [...el.querySelectorAll<HTMLElement>('[testid="week-bar"]')].map((bar) => bar.style.backgroundColor);
  expect(edge).toBe(low);
  expect(above).toBe(high);
  expect(above).not.toBe(low);
});

it('marca a escolhida e diz a que não foi lida', async () => {
  const onPick = vi.fn();
  const el = document.createElement('div');
  await act(async () => { createRoot(el).render(createElement(AccountMenu, { provider: 'claude', note: 'no limite', onPick, accounts: [
    { id: 'a', title: 'Conta A', on: true, current: true, quota: '7d 94%', week: 94 },
    { id: 'b', title: 'Conta B', on: false, quota: '', week: null },
  ] })); });
  const card = (label: string) => el.querySelector<HTMLButtonElement>(`[role="radio"][aria-label="${label}"]`)!;
  expect(card('Conta A').getAttribute('aria-checked')).toBe('true');
  expect(card('Conta A').textContent).toContain(m.switcher_atual());
  expect(card('Conta B').textContent).toContain(m.new_chat_account_unread());
  expect(el.textContent).toContain('no limite');
  await act(async () => { card('Conta B').click(); });
  expect(onPick.mock.calls).toEqual([['b']]);
});
