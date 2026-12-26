import { useCallback, useRef } from 'react';
import { View } from 'react-native';
import { WebView, type WebViewProps } from 'react-native-webview';
import { openPageLink } from '../../chat/tools/pageGesture';

type Props = Omit<WebViewProps, 'originWhitelist' | 'onShouldStartLoadWithRequest' | 'setSupportMultipleWindows'>;

// Arquivo HTML ou PDF servido pelo servidor. O HTML vem num quadro `data:`, que a lista padrão da lib barra; e com
// lista menor que '*' a lib abriria o resto no sistema sem toque, em qualquer esquema.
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
