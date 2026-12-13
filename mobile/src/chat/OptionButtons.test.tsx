// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { Linking } from 'react-native';
import { describe, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('@hangar/core/src/paraglide/messages', async (importOriginal) => ({ ...await importOriginal<object>(), comum_cancelar: () => 'cancelar', permissao_pedido: () => 'perm', comum_falha_envio_opcao: () => 'falha', opcoes_enviar_marcadas: () => 'enviar',
  native_plan_review_auto_mode: () => 'auto', native_plan_review_manual: () => 'manual', native_plan_review_changes: () => 'mudar',
  native_plan_review_approve: () => 'aprovar', comum_voltar: () => 'voltar',
  native_plan_review_bypass: () => 'bypass', native_plan_review_auto: () => 'aceitar', native_plan_review_keep: () => 'manter',
  native_plan_review_changes_placeholder: () => 'o que mudar', native_send: () => 'mandar' }));
vi.mock('../stores/aparencia', () => ({ useAparencia: () => 'amber' }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));
const haptic = vi.hoisted(() => ({ selection: vi.fn(), success: vi.fn(), error: vi.fn() }));
vi.mock('../ui/haptics', () => ({ haptic }));

import { OptionButtons } from './OptionButtons';

async function render(question: string) {
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => root.render(createElement(OptionButtons, { question, options: ['Concluí', 'Cancelar'], onSelect: vi.fn(), onCancel: vi.fn() })));
  return { container, root };
}

describe('OptionButtons: identidade exibida', () => {
  it('B idêntica não herda bloqueio nem erro da resposta atrasada de A', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    let rejectFirst!: (error: Error) => void;
    const onSelect = vi.fn()
      .mockImplementationOnce(() => new Promise<void>((_resolve, reject) => { rejectFirst = reject; }))
      .mockResolvedValue(undefined);
    const props = { question: 'Permitir?', options: ['Sim'], onSelect, onCancel: vi.fn() };
    await act(async () => root.render(createElement(OptionButtons, { ...props, interactionId: 'interaction-a' })));
    await act(async () => container.querySelector('button')!.click());
    expect(onSelect).toHaveBeenLastCalledWith(1, 'interaction-a');
    await act(async () => root.render(createElement(OptionButtons, { ...props, interactionId: 'interaction-b' })));
    await act(async () => rejectFirst(new Error('erro-antigo')));
    expect(container.textContent).not.toContain('erro-antigo');
    expect(container.querySelector('button')!.disabled).toBe(false);
    await act(async () => container.querySelector('button')!.click());
    expect(onSelect).toHaveBeenLastCalledWith(1, 'interaction-b');
    act(() => root.unmount());
  });

  it('marcar e enviar conservam o token mesmo com opções atualizadas', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    const onSelect = vi.fn(); const onSubmit = vi.fn();
    const props = { question: 'Escolha', interactionId: 'multi-a', onSelect, onSubmit, onCancel: vi.fn() };
    await act(async () => root.render(createElement(OptionButtons, { ...props, options: ['[ ] Alfa'] })));
    await act(async () => container.querySelector('button')!.click());
    await act(async () => root.render(createElement(OptionButtons, { ...props, options: ['[✔] Alfa'] })));
    const send = [...container.querySelectorAll('button')].find((b) => b.textContent === 'enviar')!;
    await act(async () => send.click());
    expect(onSelect).toHaveBeenCalledWith(1, 'multi-a');
    expect(onSubmit).toHaveBeenCalledWith('multi-a');
    await act(async () => root.render(createElement(OptionButtons, { ...props, interactionId: undefined, options: ['Sim'] })));
    await act(async () => container.querySelector('button')!.click());
    expect(onSelect).toHaveBeenLastCalledWith(1, undefined);
    act(() => root.unmount());
  });
});

describe('OptionButtons: aprovação de plano', () => {
  const opcoes = ['Yes, and use auto mode', 'Yes, manually approve edits', 'Tell Claude what to change'];
  const digitar = (el: Element, text: string) => {
    (el as HTMLTextAreaElement).value = text;
    el.dispatchEvent(new Event('input', { bubbles: true }));
  };

  const headless = ['Aprovar plano', 'Continuar planejando', 'Tell Claude what to change'];
  async function press(container: Element, label: string) {
    const button = [...container.querySelectorAll('button')].find(b => b.textContent === label);
    expect(button, label).toBeDefined();
    await act(async () => button!.click());
  }

  it('voltar das alterações preserva o rascunho só no pedido exibido', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    const onSelect = vi.fn();
    const onCancel = vi.fn();
    const show = (interactionId: string) => act(async () => root.render(createElement(OptionButtons, {
      question: 'plan', options: headless, planReview: true, interactionId, onSelect, onCancel,
    })));
    await show('a');
    await press(container, 'mudar');
    await act(async () => digitar(container.querySelector('textarea')!, 'ajuste'));
    await press(container, 'voltar');
    expect(container.querySelector('textarea')).toBeNull();
    await press(container, 'mudar');
    expect(container.querySelector('textarea')!.value).toBe('ajuste');
    await show('b');
    await press(container, 'mudar');
    expect(container.querySelector('textarea')!.value).toBe('');
    expect(onSelect).not.toHaveBeenCalled();
    expect(onCancel).not.toHaveBeenCalled();
    act(() => root.unmount());
  });

  it.each([
    { mode: 'terminal', options: opcoes, labels: ['auto', 'manual', 'mudar'] },
    { mode: 'sem-terminal', options: headless, labels: ['aprovar', 'manter', 'mudar'] },
  ])('$mode: rótulos acessíveis, feedback na opção 3 e rascunho preservado em erro', async ({ options, labels }) => {
    const container = document.createElement('div');
    const root = createRoot(container);
    let rejeitar!: (e: Error) => void;
    const onSelect = vi.fn()
      .mockResolvedValueOnce(undefined)
      .mockImplementationOnce(() => new Promise<void>((_r, reject) => { rejeitar = reject; }));
    await act(async () => root.render(createElement(OptionButtons, {
      question: 'Proceed?', options, interactionId: 'plan-a', planReview: true, onSelect, onCancel: vi.fn(),
    })));
    const botoes = labels.map(label => [...container.querySelectorAll('button')].find(b => b.textContent === label)!);
    expect(botoes.map((b) => b.getAttribute('aria-label'))).toEqual(labels);

    await act(async () => botoes[0].click());
    expect(onSelect).toHaveBeenLastCalledWith(1, 'plan-a');

    await act(async () => botoes[2].click());
    expect(onSelect).toHaveBeenCalledTimes(1);
    const enviar = () => container.querySelector<HTMLButtonElement>('button[aria-label="mandar"]')!;
    expect(enviar().disabled).toBe(true);
    await act(async () => digitar(container.querySelector('textarea')!, '  troque o passo 2 '));
    expect(enviar().disabled).toBe(false);
    await act(async () => enviar().click());
    expect(onSelect).toHaveBeenLastCalledWith(3, 'plan-a', 'troque o passo 2');
    expect(enviar().disabled).toBe(true);
    await act(async () => rejeitar(new Error('409: erro_interacao_desatualizada')));
    expect(container.querySelector('[role="alert"]')!.textContent).toBe('erro_interacao_desatualizada');
    expect((container.querySelector('textarea') as HTMLTextAreaElement).value).toBe('  troque o passo 2 ');
    act(() => root.unmount());
  });

  it('sem terminal: aprovar e continuar planejando enviam somente a opção e o ID', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    const onSelect = vi.fn();
    await act(async () => root.render(createElement(OptionButtons, {
      question: 'plan', options: headless,
      interactionId: 'headless-plan', planReview: true, onSelect, onCancel: vi.fn(),
    })));
    await press(container, 'aprovar');
    await press(container, 'manter');
    expect(onSelect.mock.calls).toEqual([[1, 'headless-plan'], [2, 'headless-plan']]);
    expect(container.querySelector('textarea')).toBeNull();
    act(() => root.unmount());
  });
});

describe('OptionButtons: links na pergunta', () => {
  it('link de uma escolha do plano abre sem responder ao pedido', async () => {
    const open = vi.spyOn(Linking, 'openURL').mockResolvedValue(undefined);
    const onSelect = vi.fn();
    const container = document.createElement('div');
    const root = createRoot(container);
    try {
      await act(async () => root.render(createElement(OptionButtons, {
        question: 'plan', options: ['[guia](https://example.test/plan)'], interactionId: 'plan-link',
        planReview: true, onSelect, onCancel: vi.fn(),
      })));
      const link = container.querySelector<HTMLElement>('[role="link"]')!;
      expect(link.textContent).toBe('guia');
      const button = link.closest('button')!;
      expect(button.getAttribute('aria-label') ?? button.textContent).toBe('guia');
      await act(async () => link.click());
      expect(open).toHaveBeenLastCalledWith('https://example.test/plan');
      expect(onSelect).not.toHaveBeenCalled();
    } finally { act(() => root.unmount()); }
  });

  it('link de permissão mantém o contraste do texto sobre o destaque', async () => {
    const container = document.createElement('div'); const root = createRoot(container);
    try {
      await act(async () => root.render(createElement(OptionButtons, {
        question: 'q', options: ['Permitir https://example.test', 'Negar'], onSelect: vi.fn(), onCancel: vi.fn(),
      })));
      const link = container.querySelector<HTMLElement>('[role="link"]')!;
      expect(link.style.color).toBe(link.parentElement!.style.color);
      expect(link.style.color).not.toBe(link.closest('button')!.style.backgroundColor);
    } finally { act(() => root.unmount()); }
  });
  it('link dentro da opção abre destino completo sem marcar nem enviar', async () => {
    const open = vi.spyOn(Linking, 'openURL').mockResolvedValue(undefined);
    const onSelect = vi.fn(); const onSubmit = vi.fn();
    const container = document.createElement('div'); const root = createRoot(container);
    const url = 'https://example.test/a_(b)?x=1&y=2#parte';
    await act(async () => root.render(createElement(OptionButtons, {
      question: 'q', options: [`[ ] [guia](${url})`], onSelect, onSubmit, onCancel: vi.fn(),
    })));
    try {
      const link = container.querySelector<HTMLElement>('[role="link"]');
      expect(link?.textContent).toBe('guia');
      await act(async () => link!.click());
      expect(open).toHaveBeenLastCalledWith(url);
      expect(onSelect).not.toHaveBeenCalled();
      expect(onSubmit).not.toHaveBeenCalled();
    } finally { act(() => root.unmount()); }
  });
  it('URL na pergunta abre fora do app com Linking.openURL', async () => {
    const open = vi.spyOn(Linking, 'openURL');
    const { container, root } = await render('srv pede para abrir https://a.com/x: confirme');
    const link = container.querySelector('[role="link"]') as HTMLElement;
    expect(link.textContent).toBe('https://a.com/x');
    await act(async () => link.click());
    expect(open).toHaveBeenCalledWith('https://a.com/x');
    act(() => root.unmount());
  });

  it('sem URL não há link', async () => {
    const { container, root } = await render('Aprovar o plano?');
    expect(container.querySelector('[role="link"]')).toBeNull();
    act(() => root.unmount());
  });
});

describe('OptionButtons: haptics', () => {
  async function mount(options: string[], onSelect: () => Promise<void>) {
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(OptionButtons, { question: 'q', options, onSelect, onCancel: vi.fn() })));
    return { container, root };
  }

  it('resposta aceita vibra sucesso; recusada vibra erro', async () => {
    vi.clearAllMocks();
    const ok = await mount(['Sim'], vi.fn().mockResolvedValue(undefined));
    await act(async () => ok.container.querySelector('button')!.click());
    expect(haptic.success).toHaveBeenCalledTimes(1);
    act(() => ok.root.unmount());
    const bad = await mount(['Sim'], vi.fn().mockRejectedValue(new Error('x')));
    await act(async () => bad.container.querySelector('button')!.click());
    expect(haptic.error).toHaveBeenCalledTimes(1);
    act(() => bad.root.unmount());
  });

  it('marcar caixa de múltipla escolha é seleção, não resultado', async () => {
    vi.clearAllMocks();
    const { container, root } = await mount(['[ ] Alfa'], vi.fn().mockResolvedValue(undefined));
    await act(async () => container.querySelector('button')!.click());
    expect(haptic.selection).toHaveBeenCalledTimes(1);
    expect(haptic.success).not.toHaveBeenCalled();
    act(() => root.unmount());
  });
});

describe('OptionButtons: permissões do Antigravity', () => {
  it('opções Permitir/Negar do Antigravity mostram o chip de permissão', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(OptionButtons, {
      question: 'Permitir: executar comando?',
      options: ['Permitir uma vez', 'Permitir nesta conversa (executar comandos)', 'Negar', 'Cancelar'],
      interactionId: 'agy-perm',
      onSelect: vi.fn(),
      onCancel: vi.fn(),
    })));
    expect(container.textContent).toContain('perm');
    act(() => root.unmount());
  });
});
