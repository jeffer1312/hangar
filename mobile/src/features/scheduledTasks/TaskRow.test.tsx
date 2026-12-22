// @vitest-environment happy-dom
import './TaskEditor.nativeSetup';
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { UnreadableTaskRow } from './TaskRow';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('mostra qual tarefa o servidor não leu, por quê, e só oferece apagar', async () => {
  const host = document.createElement('div');
  const root = createRoot(host);
  const remove = vi.fn();
  const row = { id: 'a1', reason: 'unknown variant', name: 'Resumo' };
  await act(async () => root.render(createElement(UnreadableTaskRow, { row, machine: { id: 's', label: 'servidor', color: '#fff', icon: 'Monitor' }, onDelete: remove })));
  expect(host.textContent).toContain(m.scheduled_unreadable());
  expect(host.textContent).toContain('Resumo · a1 · unknown variant');
  const buttons = [...host.querySelectorAll<HTMLButtonElement>('button')];
  expect(buttons.map((b) => b.getAttribute('aria-label'))).toEqual([`${m.scheduled_delete()}: Resumo`]);
  await act(async () => buttons[0].click());
  expect(remove).toHaveBeenCalledWith(row, 's');
  await act(async () => root.unmount());
});
