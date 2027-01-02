import type { ReactNode } from 'react';
import { Pressable, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';

/** Painel sobre a conversa, para rota `transparentModal` no Android: a folha nativa de lá fica com o arrasto e fecha ao rolar.
 *  Fecha no toque fora; o conteúdo traz o próprio X. */
export function OverlayPanel({ onClose, children }: { onClose: () => void; children: ReactNode }) {
  return (
    <View style={styles.overlay}>
      <Pressable accessible={false} style={styles.backdrop} onPress={onClose} />
      <View style={styles.panel} accessibilityViewIsModal>{children}</View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  overlay: { flex: 1, backgroundColor: 'rgba(0,0,0,0.32)' },
  backdrop: { flex: 1 },
  panel: { height: '92%', backgroundColor: theme.tokens.bg.base },
}));
