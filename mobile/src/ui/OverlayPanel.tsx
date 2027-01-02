import { useLayoutEffect, useRef, type ReactNode } from 'react';
import { Keyboard, PanResponder, Pressable, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';

/** Altura da alça dentro do painel. */
const HANDLE_INSIDE = 20;

/** Antes do conteúdo: o efeito do primeiro filho roda primeiro, e o campo que se foca sozinho continua com o teclado. */
function ReleaseKeyboard() {
  useLayoutEffect(() => { Keyboard.dismiss(); }, []);
  return null;
}

/** A folha do Android, sobre a tela de baixo: a nativa de lá fica com o arrasto e fecha quando a rolagem volta ao começo.
 *  Aqui só a alça, o toque fora, o voltar e o X do conteúdo fecham. */
export function OverlayPanel({ onClose, children }: { onClose: () => void; children: ReactNode }) {
  const close = useRef(onClose);
  close.current = onClose;
  const drag = useRef(PanResponder.create({
    onMoveShouldSetPanResponder: (_e, { dx, dy }) => dy > 8 && dy > Math.abs(dx),
    onPanResponderRelease: (_e, { dy }) => { if (dy > 48) close.current(); },
  })).current;
  return (
    <View style={styles.overlay}>
      <ReleaseKeyboard />
      <Pressable accessible={false} style={styles.backdrop} onPress={onClose} />
      <View style={styles.panel}>{children}</View>
      <View {...drag.panHandlers} style={styles.handleArea}>
        <Pressable onPress={onClose} style={styles.handle} accessibilityRole="button" accessibilityLabel={m.native_close()}>
          <View style={styles.grabber} />
        </Pressable>
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  overlay: { flex: 1, backgroundColor: 'rgba(0,0,0,0.32)' },
  backdrop: { flex: 1 },
  panel: {
    height: '92%', paddingTop: HANDLE_INSIDE, overflow: 'hidden', backgroundColor: theme.tokens.bg.base,
    borderTopLeftRadius: theme.base.radius.xl, borderTopRightRadius: theme.base.radius.xl,
  },
  // Metade para fora do painel: 44 de alvo para o dedo sem empurrar o conteúdo para baixo.
  handleArea: { position: 'absolute', left: 0, right: 0, bottom: '92%', height: 44, marginBottom: -HANDLE_INSIDE },
  handle: { flex: 1, alignItems: 'center', justifyContent: 'flex-end', paddingBottom: HANDLE_INSIDE - 12 },
  grabber: { width: 32, height: 4, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.text.muted },
}));
