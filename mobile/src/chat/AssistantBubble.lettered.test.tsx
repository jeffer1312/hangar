// @vitest-environment happy-dom
import { act, createContext, createElement, useContext, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import type { EnrichedMarkdownTextProps } from 'react-native-enriched-markdown';
import { afterEach, expect, it, vi } from 'vitest';
import { locateInMarkdown } from '@hangar/core';
import { materialColors } from '../theme/aplicarMaterial';
import type { Paleta } from '../theme/paleta';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const Palette = createContext<Paleta>('classic');
const native = vi.hoisted(() => ({ texts: [] as EnrichedMarkdownTextProps[], push: vi.fn() }));
vi.mock('react-native-unistyles', async (original) => {
  const actual = await original<typeof import('react-native-unistyles')>();
  return { ...actual, useUnistyles: () => {
    const context = actual.useUnistyles();
    const colors = materialColors('light', { paleta: useContext(Palette), acento: null });
    return { ...context, theme: { ...context.theme, ...colors } };
  } };
});
vi.mock('react-native-enriched-markdown', () => ({
  EnrichedMarkdownText: (props: EnrichedMarkdownTextProps) => {
    native.texts.push(props);
    const { markdown, markdownStyle } = props;
    return createElement('article', { 'data-spacing': markdownStyle?.list?.itemSpacing, 'data-margin': markdownStyle?.paragraph?.marginBottom }, markdown);
  },
}));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: native.push }) }));
vi.mock('../stores/servers', () => ({ useServers: Object.assign(() => null, { getState: () => ({ servers: [] }) }) }));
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
const { clearDraft, readDraft, writeDraft } = await import('../stores/drafts');
const { _resetChatsForTests } = await import('../stores/chat');
const { useComposerSend } = await import('./composerSend');
const { useCiteDialog, closeCiteDialog } = await import('../stores/citeDialog');

const TEXT = 'Feito.\n\n1. Onde?\n- A) Aqui\n- B) Ali\n\n2. Quando?\n**A) Hoje**\n**B) Amanhã**\n\nFim.';
let unmount = () => {};
afterEach(() => {
  unmount();
  useLetteredPicks.setState({}, true);
  useComposerSend.setState({}, true);
  closeCiteDialog(false);
  _resetChatsForTests();
  clearDraft('s', 'n');
  native.texts = [];
  native.push.mockClear();
});

function render(lettered: boolean, text = TEXT) {
  const container = document.createElement('div');
  const root = createRoot(container);
  const bubble = createElement(AssistantBubble, { text, serverId: 's', sessionName: 'n', eventId: 'm1', lettered, canQuote: true });
  const setPalette = (value: Paleta) => act(() => root.render(createElement(Palette.Provider, { value }, bubble)));
  setPalette('classic');
  unmount = () => act(() => root.unmount());
  return { container, setPalette };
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

it.each([true, false])('trocar a paleta mantém a hierarquia e só dá botões à resposta ativa (%s)', (active) => {
  const { container, setPalette } = render(active);
  const buttons = active ? ['[A]', '[B]'] : [];
  const order = () => [...container.querySelectorAll('article, button')].map(el => el.tagName === 'BUTTON' ? `[${el.textContent}]` : el.textContent?.trim());
  const expected = ['Feito.', '1. Onde?', 'A', 'Aqui', 'B', 'Ali', ...buttons, '2. Quando?', 'A', 'Hoje', 'B', 'Amanhã', ...buttons, 'Fim.'];
  expect(order()).toEqual(expected);
  const prompt = native.texts.find(t => t.markdown === '1. Onde?')!.markdownStyle!;
  const prose = native.texts[0].markdownStyle!;
  expect(prompt.list!.fontSize).toBeGreaterThan(prose.list!.fontSize!);
  expect(prompt.paragraph!.fontSize).toBeGreaterThan(prose.paragraph!.fontSize!);
  if (active) {
    writeDraft('s', 'n', { version: 1, text: 'obs', revision: 1, transcript: null, attachments: [], submission: null });
    act(() => container.querySelectorAll('button')[3].click());
  }
  native.texts = [];
  setPalette('neutral');
  expect(order()).toEqual(expected);
  const next = native.texts.find(t => t.markdown === '1. Onde?')!.markdownStyle!;
  expect(next.list!.fontSize).toBe(prompt.list!.fontSize);
  expect(next.paragraph!.fontSize).toBe(prompt.paragraph!.fontSize);
  expect(next.paragraph!.color).not.toBe(prompt.paragraph!.color);
  if (active) {
    const selected = container.querySelectorAll('button')[3];
    expect(selected.getAttribute('aria-label')).toBe(m.native_lettered_answer({ choice: '2B' }));
    expect(selected.getAttribute('aria-selected')).toBe('true');
    expect(readDraft('s', 'n')?.text).toBe('obs 2B');
  }
});

it('mantém links, seleção e citação na alternativa certa sem escolher a recomendada', () => {
  const text = '1. Onde?\n- **A) Abrir** — Não recomendado.\n- **B) Abrir (Recomendado)** — Use `src/app.ts`.\n- C) [Ver](https://example.org)';
  useLetteredPicks.setState({ 's::n': { message: 'm0', picks: new Map([[null, 'AB']]) } });
  const { container } = render(true, text);
  expect(native.texts.map(t => t.markdown)).toEqual([
    '1. Onde?', 'A', 'Abrir', 'Não recomendado.', 'B', 'Abrir', 'Recomendado',
    'Use [`src/app.ts`](hangar-file:src%2Fapp.ts).', 'C', '[Ver](https://example.org)',
  ]);
  expect(native.texts.every(t => t.selectable !== false && t.selectionMenuConfig && t.contextMenuItems?.[0].text === m.cite_action())).toBe(true);
  const second = native.texts.filter(t => t.markdown === 'Abrir')[1];
  second.contextMenuItems![0].onPress({ text: 'Abrir', selection: { start: 0, end: 5 } });
  expect(useCiteDialog.getState().request?.ref).toMatchObject({
    source: 'm1', text: 'Abrir', before: expect.stringMatching(/B\) $/), after: expect.stringMatching(/^ \(Recomendado\)/),
  });
  native.texts.find(t => t.markdown.includes('hangar-file:'))!.onLinkPress!({ url: 'hangar-file:src%2Fapp.ts' });
  expect(native.push).toHaveBeenCalledWith('/s/s/n/files?path=src%2Fapp.ts');
  const buttons = [...container.querySelectorAll('button')];
  expect(buttons.map(b => b.getAttribute('aria-selected'))).toEqual(['false', 'false', 'false']);
  expect(readDraft('s', 'n')).toBeNull();
  act(() => buttons[2].click());
  expect(readDraft('s', 'n')?.text).toBe('C');
  expect(useLetteredPicks.getState()['s::n']?.message).toBe('m1');
  expect(buttons[2].getAttribute('aria-selected')).toBe('true');
});

it.each([
  '1. Qual? A) azul; B) verde; C) cinza',
  'Como fica?\n- **A) texto\n- **B) texto**\n- **C) texto**',
  'Qual?\n- A) `a — b`\n- B) b\n- C) c',
])('mantém o Markdown e todos os botões quando não dá para separar %s', text => {
  const { container } = render(true, text);
  expect(native.texts.map(t => t.markdown)).toEqual([text]);
  const buttons = [...container.querySelectorAll('button')];
  expect(buttons.map(b => b.textContent)).toEqual(['A', 'B', 'C']);
  writeDraft('s', 'n', { version: 1, text: 'obs', revision: 1, transcript: null, attachments: [], submission: null });
  act(() => buttons[0].click());
  act(() => buttons[2].click());
  expect(readDraft('s', 'n')?.text).toBe('obs AC');
  expect(buttons.map(b => b.getAttribute('aria-selected'))).toEqual(['true', 'false', 'true']);
  act(() => buttons[0].click());
  expect(readDraft('s', 'n')?.text).toBe('obs C');
});

it.each(['', '```mermaid\ngraph TD\nOK-->B\n```\n'])('a citação volta ao texto repetido depois da pergunta e do diagrama (%s)', diagram => {
  const text = 'OK\n\nOnde?\n- A) Aqui\n- B) Ali\n\n' + diagram + 'OK';
  render(false, text);
  const last = native.texts.at(-1)!;
  expect(last.markdown.trim()).toBe('OK');
  last.contextMenuItems![0].onPress({ text: 'OK', selection: { start: 0, end: 2 } });
  const ref = useCiteDialog.getState().request!.ref;
  if (ref.kind !== 'quote') throw new Error('Citação esperada');
  expect(locateInMarkdown(text, ref.text, ref.before, ref.after)?.start).toBe(text.lastIndexOf('OK'));
});

it('no histórico, não separa um link por referência da definição após outra pergunta', () => {
  const text = '1. Onde?\nA) [Aqui][destino]\nB) Ali\n\n2. Como?\nA) Rápida\nB) Completa\n\n[destino]: https://example.org';
  const { container } = render(false, text);
  expect(native.texts.map(t => t.markdown)).toEqual([text]);
  expect(container.querySelectorAll('button')).toHaveLength(0);
});

it('o toque escolhe a letra da pergunta certa, e as marcadas aparecem selecionadas', () => {
  const { container } = render(true);
  const buttons = [...container.querySelectorAll('button')];
  act(() => buttons[3].click());
  expect(readDraft('s', 'n')?.text).toBe('2B');
  act(() => buttons[2].click());
  expect(readDraft('s', 'n')?.text).toBe('2AB');
  expect([...container.querySelectorAll('button')].map((b) => b.getAttribute('aria-selected'))).toEqual(['false', 'false', 'true', 'true']);
});

it('o Enviar respostas só aparece com letra em todas as perguntas e manda o campo pelo Enviar dele', async () => {
  const send = vi.fn(async () => true);
  useComposerSend.setState({ 's::n': { text: '', send } });
  const { container, setPalette } = render(true);
  const buttons = [...container.querySelectorAll('button')];
  const sendButton = () => [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === m.mobile_lettered_send());
  act(() => buttons[0].click());
  act(() => buttons[1].click());
  expect(sendButton()).toBeUndefined();
  act(() => buttons[3].click());
  const text = readDraft('s', 'n')!.text;
  act(() => useComposerSend.setState({ 's::n': { text, send } }));
  expect(container.textContent).toContain('1AB 2B');
  act(() => useComposerSend.setState({ 's::n': { text: `${text} e mais isto`, send } }));
  setPalette('neutral');
  expect(container.textContent).toContain('1AB 2B e mais isto');
  expect(send).not.toHaveBeenCalled();
  await act(async () => { sendButton()!.click(); });
  expect(send).toHaveBeenCalledTimes(1);
  expect(vibrated.success).toHaveBeenCalled();
  // Enviado, as marcações somem com o envio do campo, e o botão junto.
  act(() => useLetteredPicks.setState({}, true));
  expect(sendButton()).toBeUndefined();
});

it('sem o campo de mensagem aberto não há Enviar, mesmo com tudo marcado', () => {
  const { container } = render(true);
  act(() => useLetteredPicks.setState({ 's::n': { message: 'm1', picks: new Map([[1, 'A'], [2, 'B']]) } }));
  expect(container.textContent).not.toContain(m.mobile_lettered_send());
});
