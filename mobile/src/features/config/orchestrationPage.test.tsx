// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { OrqPolitica, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ get: vi.fn(), active: vi.fn(), conta: vi.fn() }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getOrqPoliticaForServer: calls.get,
  putOrchestrationActiveForServer: calls.active,
  putOrqContaForServer: calls.conta,
}));
vi.mock('../../stores/servers', () => ({
  useServers: (selector: (s: { active: () => Server }) => unknown) => selector({ active: () => a }),
}));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  Switch: ({ value, onValueChange, accessibilityLabel }: { value: boolean; onValueChange: (v: boolean) => void; accessibilityLabel: string }) =>
    createElement('button', { role: 'switch', 'aria-checked': value, 'aria-label': accessibilityLabel, onClick: () => onValueChange(!value) }),
}));
vi.mock('./Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('./SectionCard', () => ({ SectionCard: ({ children }: { children: ReactNode }) => createElement('article', null, children) }));
vi.mock('./PageHeader', () => ({
  Pill: ({ label, onPress }: { label: string; onPress: () => void }) => createElement('button', { onClick: onPress }, label),
  PageHeader: ({ actions }: { actions?: { label: string; onPress: () => void }[] }) =>
    createElement('header', null, actions?.map((a) => createElement('button', { key: a.label, onClick: a.onPress }, a.label))),
}));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/ProviderGlyph', () => ({ ProviderGlyph: () => null }));

import OrchestrationPage from '../../../app/config/orchestration';

const politica: OrqPolitica = {
  active: true, politica: [], mtime: 1, arquivo: '/x/orq.md',
  inventario: [{ provider: 'claude', conta: 'pessoal', apelido: 'Pessoal', modelos: [{ id: 'opus', name: 'Opus' }], reduced: false }],
} as unknown as OrqPolitica;
const restricted = {
  ...politica, politica: [{ provider: 'claude', conta: 'pessoal', apelido: 'Pessoal', modelos: ['*'], trocar: true }],
} as unknown as OrqPolitica;
const byText = (c: HTMLElement, text: string) => [...c.querySelectorAll('button')].filter((b) => b.textContent === text);
async function editAndSave(c: HTMLElement) {
  await act(async () => c.querySelector<HTMLButtonElement>('[aria-label="Pessoal"]')!.click());
  await act(async () => c.querySelector<HTMLButtonElement>(`[aria-label="${m.native_orchestration_can_switch()}"]`)!.click());
  await act(async () => byText(c, m.native_orchestration_save())[0]!.click());
}
const roots = new Set<Root>();
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(OrchestrationPage)));
  return container;
}
async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}

beforeEach(() => {
  vi.resetAllMocks();
  calls.get.mockResolvedValue(politica);
});
afterEach(unmountAll);

describe('Orquestração: sair e voltar', () => {
  it('a falha de ligar as skills que chegou com a tela fechada continua à vista e a releitura não a apaga', async () => {
    let fail: (e: Error) => void = () => {};
    calls.active.mockReturnValue(new Promise((_, reject) => { fail = reject; }));
    const first = await mount();
    await act(async () => first.querySelector<HTMLButtonElement>(`[aria-label="${m.native_orchestration_skills_enabled()}"]`)!.click());
    expect(calls.active).toHaveBeenCalledWith(a, false);
    await unmountAll();

    await act(async () => fail(new Error('arquivo travado')));
    const back = await mount();
    expect(calls.get).toHaveBeenCalledTimes(2);
    expect(back.querySelector('[role="alert"]')?.textContent).toBe('arquivo travado');
  });

  it('a conta aberta, o que foi mexido nela e o modelo digitado voltam com a tela', async () => {
    const first = await mount();
    await act(async () => first.querySelector<HTMLButtonElement>('[aria-label="Pessoal"]')!.click());
    await act(async () => first.querySelector<HTMLButtonElement>(`[aria-label="${m.native_orchestration_can_switch()}"]`)!.click());
    await act(async () => {
      const input = first.querySelector<HTMLTextAreaElement>(`[aria-label="${m.native_orchestration_model_id()}"]`)!;
      input.value = 'sonnet-novo';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await unmountAll();

    const back = await mount();
    expect(back.querySelector<HTMLTextAreaElement>(`[aria-label="${m.native_orchestration_model_id()}"]`)?.value).toBe('sonnet-novo');
    expect(back.querySelector(`[aria-label="${m.native_orchestration_can_switch()}"]`)?.getAttribute('aria-checked')).toBe('false');
  });

  it('depois de um 409, sair e voltar com a conta aberta mantém a gravação travada até recarregar', async () => {
    calls.get.mockResolvedValue(restricted);
    calls.conta.mockRejectedValue(Object.assign(new Error('mudou'), { status: 409 }));
    const first = await mount();
    await editAndSave(first);
    expect(calls.conta).toHaveBeenCalledTimes(1);
    expect(first.textContent).toContain(m.native_orchestration_file_changed());
    await unmountAll();

    // O arquivo relido tem outro mtime; o rascunho aberto ainda é do de antes.
    calls.get.mockResolvedValue({ ...restricted, mtime: 2 });
    const back = await mount();
    await act(async () => byText(back, m.native_orchestration_save())[0]!.click());
    expect(calls.conta).toHaveBeenCalledTimes(1);
    expect(byText(back, m.native_orchestration_reload()).length).toBeGreaterThan(1);
  });

  it('voltar com a conta aberta não troca o arquivo lido por baixo: a gravação leva o mtime do rascunho', async () => {
    calls.get.mockResolvedValue(restricted);
    calls.conta.mockResolvedValue({ ok: true, mtime: 3 });
    const first = await mount();
    await act(async () => first.querySelector<HTMLButtonElement>('[aria-label="Pessoal"]')!.click());
    await act(async () => first.querySelector<HTMLButtonElement>(`[aria-label="${m.native_orchestration_can_switch()}"]`)!.click());
    await unmountAll();

    // Alguém mudou o arquivo enquanto a tela estava fechada.
    calls.get.mockResolvedValue({ ...restricted, mtime: 2 });
    const back = await mount();
    await act(async () => byText(back, m.native_orchestration_save())[0]!.click());
    expect(calls.conta).toHaveBeenCalledExactlyOnceWith(a, 'pessoal', expect.objectContaining({ mtime: 1, trocar: false }));
  });

  it('voltar com a conta aberta e intocada mostra o arquivo relido e grava com o mtime novo', async () => {
    calls.get.mockResolvedValue(restricted);
    calls.conta.mockResolvedValue({ ok: true, mtime: 3 });
    const first = await mount();
    await act(async () => first.querySelector<HTMLButtonElement>('[aria-label="Pessoal"]')!.click());
    await unmountAll();

    // Mudou fora enquanto a tela estava fechada; o rascunho aberto não foi mexido.
    calls.get.mockResolvedValue({ ...restricted, mtime: 2, politica: [{ ...restricted.politica[0]!, trocar: false }] });
    const back = await mount();
    expect(back.querySelector(`[aria-label="${m.native_orchestration_can_switch()}"]`)?.getAttribute('aria-checked')).toBe('false');
    await act(async () => byText(back, m.native_orchestration_save())[0]!.click());
    expect(calls.conta).toHaveBeenCalledExactlyOnceWith(a, 'pessoal', expect.objectContaining({ mtime: 2, trocar: false }));
  });

  it('gravar a conta com uma releitura em voo não deixa o "carregando" preso', async () => {
    calls.get.mockResolvedValue(restricted);
    let finish: (v: { ok: boolean; mtime: number }) => void = () => {};
    calls.conta.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const page = await mount();
    await editAndSave(page);
    let answer: (v: OrqPolitica) => void = () => {};
    calls.get.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    await act(async () => byText(page, m.native_orchestration_reload())[0]!.click());
    expect(page.textContent).toContain(m.native_loading());

    await act(async () => finish({ ok: true, mtime: 2 }));
    await act(async () => answer(restricted));
    expect(page.textContent).not.toContain(m.native_loading());
  });
});
