import { useEffect, useRef, useState } from 'react';
import type { StyleProp, ViewStyle } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { fetchPageSource, type ThemeTokens } from '@hangar/core';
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
  const scheme = rt.themeName === 'light' ? 'light' : 'dark';
  const { tokens } = theme;
  const { fontMono } = theme.base;
  const [page, setPage] = useState<{ doc: string; background: string } | null>(null);
  // O tema entra na abertura e fica: trocar o documento recarregaria a página e perderia a rolagem.
  const latest = useRef<{ scheme: 'dark' | 'light'; tokens: ThemeTokens; fontMono: string; onFail: (message: string) => void }>({ scheme, tokens, fontMono, onFail });
  useEffect(() => { latest.current = { scheme, tokens, fontMono, onFail }; });
  const auth = headers?.Authorization;

  useEffect(() => {
    // Já aberto: o endereço muda com a rota até o servidor, e o arquivo é o mesmo (outro arquivo monta outro componente).
    if (page) return;
    const abort = new AbortController();
    fetchPageSource(`${uri}${uri.includes('?') ? '&' : '?'}download=1`, auth ? { Authorization: auth } : {}, abort.signal).then((html) => {
      if (abort.signal.aborted) return;
      const now = latest.current;
      if (!usesAppTheme(html)) { setPage({ doc: withDeviceViewport(html), background: '#fff' }); return; }
      const themed = withAppTheme(html, now.scheme, tokenVars(now.tokens, now.fontMono));
      setPage({ doc: withDeviceViewport(themed), background: now.tokens.bg.base });
    }).catch((e: unknown) => {
      if (abort.signal.aborted) return;
      const status = e instanceof Error && /^HTTP \d+$/.test(e.message) ? ` (${e.message})` : '';
      latest.current.onFail(`${m.arquivo_carregar_erro()}${status}`);
    });
    return () => abort.abort();
  }, [uri, auth]);

  if (!page) return null;
  return <DocumentWebView source={{ html: page.doc }} style={[style, { backgroundColor: page.background }]} onLoad={onLoad} />;
}
