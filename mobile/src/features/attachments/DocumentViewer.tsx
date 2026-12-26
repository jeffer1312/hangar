import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Linking, Modal, Platform, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { WebView } from 'react-native-webview';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { canShareFile, openPdfFile, shareFile } from './mediaCache';

// O servidor entrega o HTML num quadro `data:`, que a lista padrão da lib barra. Vai com `originWhitelist={['*']}`: com
// lista menor, a lib abriria o resto no sistema sem toque, em qualquer esquema.
export function loadsInDocument({ url, navigationType }: { url: string; navigationType?: string }): boolean {
  if (/^(https?|data|blob|about):/i.test(url)) return true;
  if (navigationType === 'click' && /^(mailto|tel):/i.test(url)) {
    Linking.openURL(url).catch((e: unknown) => toast.erro(e instanceof Error ? e.message : String(e)));
  }
  return false;
}

export interface DocumentItem {
  uri: string;
  headers?: Record<string, string>;
  name: string;
  kind: 'pdf' | 'html' | 'video';
}

// Documento citado (pdf/html) em tela cheia, o par do diálogo do FileAttachment do web. Baixar e
// "nova aba" viram um botão só: o navegador do celular não leva o token, então os dois saem pela
// folha de compartilhar do sistema (Salvar em Arquivos, Abrir em…).
export function DocumentViewer({ doc, onClose }: { doc: DocumentItem | null; onClose: () => void }) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const [carregando, setCarregando] = useState(true);
  const [erro, setErro] = useState('');
  const [compartilhando, setCompartilhando] = useState(false);
  // Zera no render em que o documento troca: no `onShow` do Modal o WebView já podia ter disparado
  // o `onLoad`, e o "Carregando" ficava preso.
  const [shownUri, setShownUri] = useState(doc?.uri);
  if (doc?.uri !== shownUri) {
    setShownUri(doc?.uri);
    setCarregando(true);
    setErro('');
  }

  const compartilhar = async () => {
    if (!doc) return;
    setCompartilhando(true);
    try {
      await shareFile(doc.uri, doc.headers, doc.name);
    } catch (e) {
      toast.erro(e instanceof Error ? e.message : String(e));
    } finally {
      setCompartilhando(false);
    }
  };

  const semLeitor = doc?.kind === 'pdf' && Platform.OS === 'android';

  return (
    <Modal
      visible={!!doc}
      animationType="slide"
      onRequestClose={onClose}
    >
      {doc ? (
        <View style={[styles.root, { paddingTop: insets.top, paddingBottom: insets.bottom, backgroundColor: theme.tokens.bg.base }]}>
          <View style={styles.bar}>
            <Text style={[styles.name, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{doc.name}</Text>
            {canShareFile ? (
              <Pressable onPress={() => void compartilhar()} disabled={compartilhando} style={styles.btn} accessibilityRole="button"
                accessibilityLabel={m.anexos_baixar({ nome: doc.name })} accessibilityState={{ busy: compartilhando }}>
                {compartilhando ? <ActivityIndicator color={theme.tokens.text.secondary} /> : <Icon name="Share" size={18} color={theme.tokens.text.secondary} />}
              </Pressable>
            ) : null}
            <Pressable onPress={onClose} style={styles.btn} accessibilityRole="button" accessibilityLabel={m.anexos_fechar_visualizacao()}>
              <Icon name="X" size={20} color={theme.tokens.text.secondary} />
            </Pressable>
          </View>
          {semLeitor ? (
            <PdfReader key={doc.uri} uri={doc.uri} headers={doc.headers} name={doc.name} />
          ) : (
            <>
              {carregando && !erro ? (
                <View style={styles.loading}>
                  <ActivityIndicator color={theme.tokens.text.muted} />
                  <Text style={[styles.msg, { color: theme.tokens.text.muted }]}>{m.comum_carregando()}</Text>
                </View>
              ) : null}
              {erro ? <Text style={[styles.msg, { color: theme.tokens.status.error }]} accessibilityRole="alert">{erro}</Text> : null}
              <WebView
                source={{ uri: doc.uri, headers: doc.headers }}
                originWhitelist={['*']}
                onShouldStartLoadWithRequest={loadsInDocument}
                style={styles.web}
                onLoadStart={() => setCarregando(true)}
                onLoad={() => setCarregando(false)}
                onError={(e) => { setCarregando(false); setErro(e.nativeEvent.description || m.arquivo_carregar_erro()); }}
                onHttpError={(e) => {
                  setCarregando(false);
                  const d = e.nativeEvent.description;
                  setErro(d ? `HTTP ${e.nativeEvent.statusCode}: ${d}` : m.arquivo_carregar_erro());
                }}
              />
            </>
          )}
        </View>
      ) : null}
    </Modal>
  );
}

export function PdfReader({ uri, headers, name }: Pick<DocumentItem, 'uri' | 'headers' | 'name'>) {
  const { theme } = useUnistyles();
  const busy = useRef(false);
  const mounted = useRef(true);
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  const open = async () => {
    if (busy.current) return;
    busy.current = true;
    setOpening(true);
    setError('');
    try {
      await openPdfFile(uri, headers, name, () => mounted.current);
    } catch (e) {
      if (mounted.current) setError(e instanceof Error ? e.message : String(e));
    } finally {
      busy.current = false;
      if (mounted.current) setOpening(false);
    }
  };
  return (
    <View style={styles.pdf}>
      <Pressable onPress={() => void open()} disabled={opening} style={styles.pdfButton}
        accessibilityRole="button" accessibilityLabel={m.native_pdf_open()} accessibilityState={{ busy: opening }}>
        {opening ? <ActivityIndicator color={theme.tokens.accent.base} /> : null}
        <Text style={styles.pdfButtonText}>{m.native_pdf_open()}</Text>
      </Pressable>
      {error ? <Text style={[styles.msg, { color: theme.tokens.status.error }]} accessibilityRole="alert">{error}</Text> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  pdf: { padding: theme.base.space[3], gap: theme.base.space[2] },
  pdfButton: { minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.accent.dim },
  pdfButtonText: { color: theme.tokens.accent.base, fontSize: theme.base.text.sm },
  root: { flex: 1 },
  bar: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingLeft: theme.base.space[4],
    paddingRight: theme.base.space[2],
    borderBottomWidth: 1,
    borderBottomColor: theme.tokens.border.subtle,
  },
  name: { flex: 1, fontSize: theme.base.text.sm, fontFamily: theme.base.fontMono },
  btn: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  loading: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], padding: theme.base.space[3] },
  msg: { fontSize: theme.base.text.sm, padding: theme.base.space[3] },
  web: { flex: 1, backgroundColor: '#fff' },
}));
