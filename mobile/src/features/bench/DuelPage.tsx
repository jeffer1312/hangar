import { useCallback, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Text, View, useWindowDimensions, type LayoutChangeEvent } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { WebView } from 'react-native-webview';
import { Image } from 'expo-image';
import { benchDuelShot, benchDuelShotState, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors } from '../config/colors';
import { Button } from '../config/WhatsAppParts';
import { withDeviceViewport } from '../../chat/tools/pageViewport';

export type DuelDevice = 'pc' | 'phone';
/** O que se sabe do HTML de uma página; `null` = ainda buscando. */
export type DuelPageLoad = { html: string } | { error: string } | null;

const PC_WIDTH = 1280;
const PHONE_WIDTH = 390;
const FRAME_HEIGHT = 470;

// Só o documento inicial, e o índice dentro dele (`#precos`), que no iOS também passa pelo filtro.
const stays = ({ url }: { url: string }) => /^about:(blank(#|$)|srcdoc)/.test(url);

/** Uma página do duelo, viva e isolada: chega como texto, sem token, sem canal com o app e sem rede. No computador ela é
 *  desenhada em 1280 e encolhida para caber. */
export function DuelPage({ load, letter, device, mark }: { load: DuelPageLoad; letter: string; device: DuelDevice; mark?: 'win' | 'lose' }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const { width: screen } = useWindowDimensions();
  const [measured, setMeasured] = useState(0);
  // `opened` recomeça a página que caiu.
  const [opened, setOpened] = useState(0);
  const [crashed, setCrashed] = useState(false);
  const onLayout = useCallback((e: LayoutChangeEvent) => setMeasured(e.nativeEvent.layout.width), []);
  const crash = useCallback(() => setCrashed(true), []);
  const html = load && 'html' in load ? load.html : '';
  const source = useMemo(() => ({ html: withDeviceViewport(html) }), [html]);
  const width = measured || screen - 2 * theme.base.space[3] - 2;
  const pageWidth = device === 'pc' ? PC_WIDTH : Math.min(PHONE_WIDTH, width);
  const scale = device === 'pc' ? width / PC_WIDTH : 1;
  return (
    <View style={[styles.card, { borderColor: mark === 'win' ? theme.tokens.status.success : c.borderStrong }, mark === 'lose' && styles.lost]}>
      <View style={[styles.head, { borderBottomColor: c.border }]}>
        <View style={[styles.letter, { backgroundColor: c.text }]}><Text style={[styles.letterText, { color: theme.tokens.text.inverse }]}>{letter}</Text></View>
      </View>
      <View style={[styles.frame, { backgroundColor: c.inset }]} onLayout={onLayout} accessibilityLabel={m.bench_mobile_duel_page({ letra: letter })}>
        {!load ? <View style={styles.center} accessibilityRole="progressbar" accessibilityLabel={m.comum_carregando()}><ActivityIndicator color={c.accent} /></View>
          : 'error' in load ? null
          : crashed ? <View style={styles.center} accessibilityRole="alert">
            <Text style={[styles.note, { color: c.muted }]}>{m.bench_mobile_duel_page_crashed()}</Text>
            <Button kind="ghost" label={m.bench_mobile_duel_page_reopen()} onPress={() => { setCrashed(false); setOpened((n) => n + 1); }} />
          </View>
          : <View style={[styles.page, { width: pageWidth, height: FRAME_HEIGHT / scale, transform: [{ scale }], alignSelf: device === 'pc' ? 'flex-start' : 'center' }]}>
            <WebView
              key={opened}
              source={source}
              style={styles.web}
              // Com '*' toda navegação passa pelo filtro; com uma lista menor, a própria lib abriria o resto no navegador.
              originWhitelist={['*']}
              onShouldStartLoadWithRequest={stays}
              setSupportMultipleWindows={false}
              javaScriptCanOpenWindowsAutomatically={false}
              incognito
              cacheEnabled={false}
              sharedCookiesEnabled={false}
              thirdPartyCookiesEnabled={false}
              allowFileAccess={false}
              allowsLinkPreview={false}
              mediaCapturePermissionGrantType="deny"
              nestedScrollEnabled
              bounces={false}
              overScrollMode="never"
              automaticallyAdjustContentInsets={false}
              onContentProcessDidTerminate={crash}
              onRenderProcessGone={crash}
              onError={crash}
            />
          </View>}
      </View>
    </View>
  );
}

/** A imagem de uma página pronta. `label`: o que fica no lugar dela quando o servidor não sabe desenhar. */
export function DuelThumb({ server, runId, page, label, onUnsupported }: {
  server: Server; runId: string; page: string; label: string; onUnsupported: () => void;
}) {
  const c = useSettingsColors();
  const [state, setState] = useState<'image' | 'unsupported' | 'failed'>('image');
  const [attempt, setAttempt] = useState(0);
  // Só uma repetição sozinha: imagem que o servidor entrega e o aparelho não abre giraria para sempre.
  const retried = useRef(false);
  const again = () => { setState('image'); setAttempt((n) => n + 1); };
  const failed = async () => {
    const now = await benchDuelShotState(server, runId, page);
    if (now === 'ready' && !retried.current) { retried.current = true; again(); return; }
    setState(now === 'unsupported' ? 'unsupported' : 'failed');
    if (now === 'unsupported') onUnsupported();
  };
  if (state === 'unsupported') return <View style={[styles.center, styles.thumb, { borderColor: c.borderStrong, backgroundColor: c.inset }]}>
    <Text style={[styles.thumbLabel, { color: c.muted }]}>{label}</Text>
  </View>;
  if (state === 'failed') return <Pressable onPress={() => { retried.current = false; again(); }} accessibilityRole="button" accessibilityLabel={`${label}: ${m.bench_mobile_duel_image_failed()}`}
    style={[styles.center, styles.thumb, { borderColor: c.borderStrong, backgroundColor: c.inset }]}>
    <Text style={[styles.note, { color: c.muted }]}>{m.bench_mobile_duel_image_failed()}</Text>
  </Pressable>;
  // A imagem é da página inteira: o cartão mostra o começo dela.
  return <View style={[styles.thumb, { borderColor: c.borderStrong }]} accessible accessibilityRole="image" accessibilityLabel={label}>
    <Image key={attempt} source={benchDuelShot(server, runId, page)} style={styles.image} contentFit="cover" contentPosition="top"
      transition={150} onError={() => void failed()} />
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { borderWidth: 2, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  lost: { opacity: 0.38 },
  head: { flexDirection: 'row', alignItems: 'center', padding: theme.base.space[2], borderBottomWidth: 1 },
  letter: { width: 30, height: 30, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  letterText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold },
  frame: { height: FRAME_HEIGHT, overflow: 'hidden' },
  // Fundo branco fixo: a página é julgada como foi feita, sem as cores do app.
  page: { transformOrigin: 'top left', backgroundColor: '#ffffff' },
  web: { flex: 1, backgroundColor: '#ffffff' },
  center: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[3], padding: theme.base.space[3] },
  note: { fontSize: theme.base.text.xs, lineHeight: 18, textAlign: 'center' },
  // Proporção de uma janela de computador.
  thumb: { width: '100%', aspectRatio: 1.6, flex: 0, borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  thumbLabel: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, textAlign: 'center' },
  image: { width: '100%', height: '100%', backgroundColor: '#ffffff' },
}));
