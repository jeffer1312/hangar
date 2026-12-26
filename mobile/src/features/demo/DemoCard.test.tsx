// @vitest-environment happy-dom
import React, { act } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const push = vi.hoisted(() => vi.fn());
vi.mock('expo-router', () => ({ useRouter: () => ({ push }) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));

import { DemoCard } from './DemoCard';
import { mountElement, unmountAll } from '../../tests/dom';
import * as m from '@hangar/core/src/paraglide/messages';

const button = (el: HTMLElement, label: string) => el.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const click = (el: HTMLElement, label: string) => act(async () => button(el, label)!.click());
beforeEach(() => push.mockReset());
afterEach(unmountAll);

it('conversa parada convida a instalar e a tirar dúvida', async () => {
  const el = await mountElement(<DemoCard working={false} replyId={null} />);
  expect(el.textContent).toContain(m.demo_done_title());
  await click(el, m.demo_see_install());
  await click(el, m.demo_question());
  expect(push.mock.calls).toEqual([['/install'], ['/help']]);
});

it('conversa trabalhando diz que o agente é de exemplo, sem "Voltar ao exemplo"', async () => {
  const el = await mountElement(<DemoCard working replyId={null} />);
  expect(el.textContent).toContain(m.demo_example_title());
  expect(el.textContent).toContain(m.demo_example_body());
  expect(button(el, m.demo_back())).toBeNull();
});

it.each([[false, true], [true, false]])('depois de um texto digitado (trabalhando: %s), "Voltar ao exemplo" fecha o cartão', async (working, invites) => {
  const el = await mountElement(<DemoCard working={working} replyId="demo-reply-1" />);
  expect(el.textContent).toContain(m.demo_example_title());
  await click(el, m.demo_back());
  expect(el.textContent).not.toContain(m.demo_example_title());
  expect(el.textContent!.includes(m.demo_done_title())).toBe(invites);
  expect(push).not.toHaveBeenCalled();
});
