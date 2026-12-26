// @vitest-environment happy-dom
// Quadro e canvas usam o mesmo card: o do orquestrador sem LLM não tem campo de digitar (não há
// modelo para ler) e o botão leva à sessão do árbitro. Card comum mantém o campo.
import { describe, it, expect, vi } from 'vitest';
import { mount, unmount, tick } from 'svelte';
import BoardCard from './BoardCard.svelte';
import * as m from '../paraglide/messages';
import type { BoardRow } from '../screens/Board.svelte';
import { selectOptionForServer } from '@hangar/core';

vi.mock('@hangar/core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@hangar/core')>()),
  getHistoryTailCached: vi.fn(async () => ({ evs: [], at: 0 })),
  getHistoryTailForServer: vi.fn(async () => []),
  selectOptionForServer: vi.fn(async () => {}),
  fetchCotacao: vi.fn(async () => null),
}));

function montar(over: Partial<BoardRow>) {
  const el = document.createElement('div');
  document.body.appendChild(el);
  const onOpenArbiter = vi.fn();
  const comp = mount(BoardCard, {
    target: el,
    props: {
      session: { name: 'g1-orq', serverId: 'srv', state: 'idle', ...over } as BoardRow,
      server: { id: 'srv', label: 'S', baseUrl: 'http://x', token: 't' },
      color: '#fff',
      draft: '',
      onDraftChange: vi.fn(),
      pending: [],
      updatePending: vi.fn(),
      sendError: '',
      onSendError: vi.fn(),
      onOpen: vi.fn(),
      onOpenArbiter,
    },
  });
  return { el, comp, onOpenArbiter };
}

describe('BoardCard: orquestrador sem LLM', () => {
  it('mostra o endereço na pergunta e na opção sem acionar a resposta', async () => {
    const url = 'https://example.test/guia?q=1#fim';
    const { el, comp } = montar({ name: 's1', provider: 'claude', state: 'awaiting_input', question: url, options: [`[guia](${url})`] });
    try {
      await vi.waitFor(() => expect(el.querySelector('.bc-opt')).not.toBeNull(), { timeout: 5000 });
      expect(el.querySelector('.bc-question p a')?.getAttribute('href')).toBe(url);
      const button = el.querySelector<HTMLButtonElement>('.bc-opt')!;
      const link = button.querySelector('a');
      expect(link?.getAttribute('href')).toBe(url);
      link!.addEventListener('click', e => e.preventDefault());
      link!.click();
      expect(selectOptionForServer).not.toHaveBeenCalled();
      button.click();
      expect(selectOptionForServer).toHaveBeenCalledWith(expect.anything(), 's1', 1, undefined);
    } finally { await unmount(comp); el.remove(); }
  });
  it('sem campo de digitar; o botão abre o árbitro', async () => {
    const { el, comp, onOpenArbiter } = montar({ provider: 'orq', orq_arbiter: 'arb' });
    await tick();
    expect(el.querySelector('textarea')).toBeNull();
    const btn = el.querySelector<HTMLButtonElement>('.bc-arbiter');
    expect(btn?.textContent?.trim()).toBe(m.orq_talk_to_arbiter());
    btn!.click();
    expect(onOpenArbiter).toHaveBeenCalledWith('arb');
    unmount(comp);
  });

  it('sem glifo de provider: não roda agente', async () => {
    const { el, comp } = montar({ provider: 'orq', orq_arbiter: 'arb' });
    await tick();
    expect(el.querySelector('.prov-chip')).toBeNull();
    unmount(comp);
  });

  it('sem árbitro registrado o botão fica desligado', async () => {
    const { el, comp } = montar({ provider: 'orq', orq_arbiter: null });
    await tick();
    expect(el.querySelector<HTMLButtonElement>('.bc-arbiter')?.disabled).toBe(true);
    unmount(comp);
  });

  it('card comum mantém o campo e não tem o botão', async () => {
    const { el, comp } = montar({ name: 's1', provider: 'claude' });
    await tick();
    expect(el.querySelector('textarea')).not.toBeNull();
    expect(el.querySelector('.bc-arbiter')).toBeNull();
    unmount(comp);
  });
});
