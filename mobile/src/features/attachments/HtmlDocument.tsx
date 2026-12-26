import { useEffect, useMemo, useRef, useState } from 'react';
import type { StyleProp, ViewStyle } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { tokenVars, usesAppTheme, withAppTheme } from '../../chat/tools/pageTheme';
import { withDeviceViewport } from '../../chat/tools/pageViewport';
import { DocumentWebView } from './DocumentWebView';

// Arquivo .html da sessão: baixa o original (`download=1`, o token só no cabeçalho) e o abre sem endereço, longe do
// servidor. O que conta com as cores do Hangar recebe o tema do app; o resto fica como foi desenhado.
export function HtmlDocument({ uri, headers, style, onLoad, onFail }: {
  uri: string;
  headers?: Record<string, string>;
  style: StyleProp<ViewStyle>;
  onLoad: () => void;
  onFail: (message: string) => void;
}) {
  const { theme, rt } = useUnistyles();
  const [html, setHtml] = useState<string | null>(null);
  const fail = useRef(onFail);
  useEffect(() => { fail.current = onFail; });
  const auth = headers?.Authorization;

  useEffect(() => {
    const abort = new AbortController();
    setHtml(null);
    void (async () => {
      let status = 0;
      try {
        const r = await fetch(`${uri}${uri.includes('?') ? '&' : '?'}download=1`,
          { headers: auth ? { Authorization: auth } : undefined, signal: abort.signal });
        if (!r.ok) { status = r.status; throw new Error('http'); }
        const text = await r.text();
        if (!abort.signal.aborted) setHtml(text);
      } catch {
        if (!abort.signal.aborted) fail.current(status ? `${m.arquivo_carregar_erro()} (HTTP ${status})` : m.arquivo_carregar_erro());
      }
    })();
    return () => abort.abort();
  }, [uri, auth]);

  const themed = html !== null && usesAppTheme(html);
  const scheme = rt.themeName === 'light' ? 'light' : 'dark';
  const doc = useMemo(() => {
    if (html === null) return null;
    return withDeviceViewport(themed ? withAppTheme(html, scheme, tokenVars(theme.tokens, theme.base.fontMono)) : html);
  }, [html, themed, scheme, theme.tokens, theme.base.fontMono]);

  if (doc === null) return null;
  return <DocumentWebView source={{ html: doc }} style={[style, { backgroundColor: themed ? theme.tokens.bg.base : '#fff' }]} onLoad={onLoad} />;
}
