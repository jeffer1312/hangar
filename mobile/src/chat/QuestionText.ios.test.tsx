// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { Linking } from 'react-native';
import { expect, it, vi } from 'vitest';
import { QuestionText } from './QuestionText.ios';

const native = vi.hoisted(() => ({
  markdown: '', selectable: false, onLinkPress: (_event: { url: string }) => {},
}));
vi.mock('react-native-enriched-markdown', () => ({
  EnrichedMarkdownText: (props: typeof native) => { Object.assign(native, props); return null; },
}));

it('preserva o código que contém crases e abre apenas o destino do link externo ao código', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  const root = createRoot(document.createElement('div'));
  const open = vi.spyOn(Linking, 'openURL').mockResolvedValue(undefined);
  const code = '``const x = `[guia](https://example.test/codigo)`;``';
  const url = 'https://example.test/a_(b)?x=1&y=2#parte';
  try {
    await act(async () => root.render(createElement(QuestionText, {
      children: code + ' [manual](' + url + ')',
    })));
    expect(native.selectable).toBe(true);
    expect(native.markdown).toContain(code);
    expect(native.markdown.replaceAll('\\', '')).toContain('[manual](<' + url + '>)');
    expect(open).not.toHaveBeenCalled();
    native.onLinkPress({ url });
    expect(open).toHaveBeenCalledWith(url);
  } finally {
    await act(async () => root.unmount());
    open.mockRestore();
    vi.unstubAllGlobals();
  }
});
