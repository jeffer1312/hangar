import type { ReactNode } from 'react';
import { ScrollView, useWindowDimensions, View } from 'react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { tallSheetHeight } from './sheetHeight';

/** Conteúdo de `Sheet` que pode passar da tela: rola, com o rodapé sempre à vista embaixo. Vai numa folha `auto` sem `scrollable`.
 *  `tall`: ocupa a altura grande; use com campo de texto, para o teclado encolher a rolagem em vez de cobrir o rodapé.
 *  Quem troca o conteúdo com a folha aberta troca a `key`, para a rolagem voltar ao topo. */
export function SheetBody({ tall = false, footer, children }: { tall?: boolean; footer?: ReactNode; children: ReactNode }) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const max = tallSheetHeight(height);
  const bottom = Math.max(insets.bottom, theme.base.space[4]);
  // Deslocamento calculado, e não medido: a folha encosta no fim da tela, e a medida sairia errada com ela ainda subindo.
  return (
    <View>
      {/* `key`: desligado com o teclado aberto, ele deixaria o espaço do teclado na folha. */}
      <KeyboardAvoidingView key={tall ? 'tall' : 'auto'} behavior="padding" keyboardVerticalOffset={height - max} enabled={tall} style={tall ? { height: max } : { maxHeight: max }}>
        <ScrollView style={!tall && styles.fit} contentContainerStyle={[styles.content, !footer && { paddingBottom: bottom }]}
          nestedScrollEnabled alwaysBounceVertical={false} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">
          {children}
        </ScrollView>
        {footer ? <View style={[styles.footer, { paddingBottom: bottom }]}>{footer}</View> : null}
      </KeyboardAvoidingView>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  fit: { flexGrow: 0 },
  content: { padding: theme.base.space[4], gap: theme.base.space[3] },
  footer: { paddingTop: theme.base.space[3], paddingHorizontal: theme.base.space[4], gap: theme.base.space[2], borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: theme.tokens.border.default },
}));
