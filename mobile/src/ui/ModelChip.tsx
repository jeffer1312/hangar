import type { ReactNode } from 'react';
import { Text, View, type StyleProp, type ViewStyle } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { providerName, type ModelRef, type Provider } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { misturar } from '../theme/paleta';
import { ProviderGlyph, providerColor } from './ProviderGlyph';

/** Logo e nome do modelo na cor do agente, com a conta menor ao lado: igual na bandeja e na mensagem enviada. */
export function ModelChip({ model, style, children }: {
  model: Pick<ModelRef, 'provider' | 'label' | 'accountLabel'>; style?: StyleProp<ViewStyle>; children?: ReactNode;
}) {
  const { theme, rt } = useUnistyles();
  const color = providerColor(model.provider, rt.themeName !== 'light');
  // A cor de marca pura não tem contraste sobre a própria tinta: puxa um terço para a do texto.
  const ink = misturar(color, theme.tokens.text.primary, 0.3);
  const agent = providerName(model.provider as Provider);
  const place = model.accountLabel ? m.model_ref_account({ agent, account: model.accountLabel }) : agent;
  return (
    <View style={[styles.chip, { backgroundColor: `${color}2b` }, style]}>
      <View style={styles.content} accessible accessibilityLabel={`${m.cite_model()}: ${model.label}, ${place}`}>
        <ProviderGlyph provider={model.provider} size={13} inline />
        <Text style={[styles.name, { color: ink }]} numberOfLines={1}>{model.label}</Text>
        {model.accountLabel ? <Text style={[styles.account, { color: ink }]} numberOfLines={1}>{model.accountLabel}</Text> : null}
      </View>
      {children}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  chip: { flexDirection: 'row', alignItems: 'center', alignSelf: 'flex-start', maxWidth: '100%', minHeight: 23, paddingLeft: 6, paddingRight: theme.base.space[2],
    borderRadius: 7, borderCurve: 'continuous' },
  content: { flexDirection: 'row', alignItems: 'center', flexShrink: 1, gap: 5 },
  name: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  account: { flexShrink: 1, fontSize: theme.base.text.xs, opacity: 0.75 },
}));
