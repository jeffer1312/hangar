import { useCallback, useRef } from 'react';
import { View } from 'react-native';
import { WebView, type WebViewProps } from 'react-native-webview';
import { openPageLink } from '../../chat/tools/pageGesture';

type Props = Omit<WebViewProps, 'originWhitelist' | 'onShouldStartLoadWithRequest' | 'setSupportMultipleWindows'>;

// Arquivo HTML ou PDF aberto no app. Com lista menor que '*' a lib abriria no sistema, sem toque, o que ficasse de fora
// dela, em qualquer esquema; o filtro abaixo decide.
export function DocumentWebView(props: Props) {
  const touchedAt = useRef(0);
  const loads = useCallback(({ url }: { url: string }) => {
    if (/^(https?|data|blob|about):/i.test(url)) return true;
    if (/^(mailto|tel):/i.test(url)) openPageLink(url, touchedAt);
    return false;
  }, []);
  return (
    <View style={{ flex: 1 }} onTouchStart={() => { touchedAt.current = Date.now(); }}>
      {/* Sem janela nova: no Android ela escaparia do filtro. */}
      <WebView {...props} originWhitelist={['*']} onShouldStartLoadWithRequest={loads} setSupportMultipleWindows={false} />
    </View>
  );
}
