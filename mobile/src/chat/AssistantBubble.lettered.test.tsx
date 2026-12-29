// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import type { MarkdownStyle } from 'react-native-enriched-markdown';
import { afterEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const picked = vi.hoisted(() => vi.fn());
vi.mock('./pickLetter', () => ({ pickLetter: picked }));
vi.mock('react-native-enriched-markdown', () => ({
  EnrichedMarkdownText: ({ markdown, markdownStyle }: { markdown: string; markdownStyle: MarkdownStyle }) =>
    createElement('article', { 'data-spacing': markdownStyle.list?.itemSpacing, 'data-margin': markdownStyle.paragraph?.marginBottom }, markdown),
}));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock('../stores/servers', () => ({ useServers: () => null }));
vi.mock('../stores/aparencia', () => ({ useAparencia: () => false }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));
vi.mock('./BubbleActions', () => ({ BubbleActions: () => null }));
// Anexos, diagrama e gráfico têm testes próprios e puxam o expo, que fora do Metro não carrega.
vi.mock('./ImageThumb', () => ({ ImageThumb: () => null }));
vi.mock('./AudioChip', () => ({ AudioChip: () => null }));
vi.mock('./FileCard', () => ({ FileCard: () => null }));
vi.mock('./MermaidBlock', () => ({ MermaidBlock: () => null }));
vi.mock('./TableChart', () => ({ TableChart: () => null }));
vi.mock('./ArquivoChip', () => ({ ArquivoChip: () => null }));
vi.mock('../features/attachments/DocumentViewer', () => ({ DocumentViewer: () => null }));
vi.mock('./tableChartPref', () => ({ getTableChartPref: () => 'table', setTableChartPref: vi.fn() }));
vi.mock('../ui/Toast', () => ({ toast: { erro: vi.fn() } }));
const vibrated = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }));
vi.mock('../ui/haptics', () => ({ haptic: { selection: vi.fn(), ...vibrated } }));
vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return {
    ...native,
    Pressable: (props: { onPress?: () => void; accessibilityLabel?: string; accessibilityState?: { selected?: boolean }; children?: ReactNode }) =>
      createElement('button', { onClick: props.onPress, 'aria-label': props.accessibilityLabel, 'aria-selected': props.accessibilityState?.selected }, props.children),
  };
});

const { AssistantBubble } = await import('./AssistantBubble');
const { PreviewBubble } = await import('./PreviewBubble');
const { useLetteredPicks } = await import('../stores/letteredPicks');
const { useComposerSend } = await import('./composerSend');

const TEXT = 'Feito.\n\n1. Onde?\n- A) Aqui\n- B) Ali\n\n2. Quando?\n**A) Hoje**\n**B) Amanhã**\n\nFim.';
let unmount = () => {};
afterEach(() => { unmount(); useLetteredPicks.setState({}, true); useComposerSend.setState({}, true); picked.mockClear(); });

function render(lettered: boolean) {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(AssistantBubble, { text: TEXT, serverId: 's', sessionName: 'n', eventId: 'm1', lettered })));
  unmount = () => act(() => root.unmount());
  return container;
}

it('mantém a lista inteira e com o mesmo espaçamento da prévia à resposta, só na conversa', () => {
  const text = 'Resumo\n\n- Um\n- Dois\n\nFim.';
  const container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  for (const bubble of [
    createElement(PreviewBubble, { text, md: true, streaming: false }),
    createElement(AssistantBubble, { text, sessionName: 'n', serverId: 's', eventId: 'm1' }),
  ]) {
    act(() => root.render(bubble));
    const articles = container.querySelectorAll('article');
    expect(articles).toHaveLength(1);
    expect(articles[0].textContent).toBe(text);
    expect(articles[0].dataset.spacing).toBe('8');
    expect(articles[0].dataset.margin).toBe('12');
  }
  act(() => root.render(createElement(AssistantBubble, { text, serverId: 's' })));
  expect(container.querySelector('article')!.dataset.spacing).toBeUndefined();
});

it('cada pergunta ganha as letras logo abaixo dela, e o resto da resposta continua inteiro', () => {
  const container = render(true);
  const order = [...container.querySelectorAll('article, button')].map((el) => (el.tagName === 'BUTTON' ? `[${el.textContent}]` : el.textContent?.trim()));
  expect(order).toEqual(['Feito.\n\n1. Onde?\n- A) Aqui\n- B) Ali', '[A]', '[B]', '2. Quando?\n**A) Hoje**\n**B) Amanhã**', '[A]', '[B]', 'Fim.']);
  expect(container.querySelectorAll('button')[3].getAttribute('aria-label')).toBe(m.native_lettered_answer({ choice: '2B' }));
});

it('sem ser a última resposta, a resposta é um texto só e sem letras', () => {
  const container = render(false);
  expect(container.querySelectorAll('button')).toHaveLength(0);
  expect(container.querySelectorAll('article')).toHaveLength(1);
});

it('o toque escolhe a letra da pergunta certa, e as marcadas aparecem selecionadas', () => {
  const container = render(true);
  const buttons = [...container.querySelectorAll('button')];
  act(() => buttons[3].click());
  expect(picked).toHaveBeenCalledWith('s', 'n', 'm1', 2, 'B');
  act(() => useLetteredPicks.setState({ 's::n': { message: 'm1', picks: new Map([[2, 'AB']]) } }));
  expect([...container.querySelectorAll('button')].map((b) => b.getAttribute('aria-selected'))).toEqual(['false', 'false', 'true', 'true']);
});

it('o Enviar respostas só aparece com letra em todas as perguntas e manda o campo pelo Enviar dele', async () => {
  const send = vi.fn(async () => true);
  useComposerSend.setState({ 's::n': { text: '1A 2B e mais isto', send } });
  const container = render(true);
  const sendButton = () => [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === m.mobile_lettered_send());
  act(() => useLetteredPicks.setState({ 's::n': { message: 'm1', picks: new Map([[1, 'A']]) } }));
  expect(sendButton()).toBeUndefined();
  act(() => useLetteredPicks.setState({ 's::n': { message: 'm1', picks: new Map([[1, 'A'], [2, 'B']]) } }));
  expect(container.textContent).toContain('1A 2B e mais isto');
  await act(async () => { sendButton()!.click(); });
  expect(send).toHaveBeenCalledTimes(1);
  expect(vibrated.success).toHaveBeenCalled();
  // Enviado, as marcações somem com o envio do campo, e o botão junto.
  act(() => useLetteredPicks.setState({}, true));
  expect(sendButton()).toBeUndefined();
});

it('sem o campo de mensagem aberto não há Enviar, mesmo com tudo marcado', () => {
  const container = render(true);
  act(() => useLetteredPicks.setState({ 's::n': { message: 'm1', picks: new Map([[1, 'A'], [2, 'B']]) } }));
  expect(container.textContent).not.toContain(m.mobile_lettered_send());
});
