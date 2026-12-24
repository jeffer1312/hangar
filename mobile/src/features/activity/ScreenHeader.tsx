import type { ReactNode } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { HeaderBack } from '../../ui/glassHeader';
import { Icon } from '../../ui/Icon';
import { PressScale } from './ActivityParts';

/** Cabeçalho de cada tela da folha. `collapsable` desligado: o iOS mede a folha pelas views que existem de fato. */
export function ScreenHeader({ title, subtitle, badge, onBack, onClose }: {
  title: string; subtitle?: ReactNode; badge?: ReactNode; onBack?: () => void; onClose?: () => void;
}) {
  const { theme } = useUnistyles();
  return (
    <View collapsable={false} style={[styles.header, onBack ? styles.headerWithBack : undefined, { borderBottomColor: theme.tokens.border.subtle }]}>
      {onBack ? <View style={styles.back}><HeaderBack onPress={onBack} /></View> : null}
      <View style={styles.titles}>
        <Text style={[onBack ? styles.detailTitle : styles.title, { color: theme.tokens.text.primary }]} numberOfLines={onBack ? 2 : 1} accessibilityRole="header">{title}</Text>
        {subtitle ? <View style={styles.subtitle}>{subtitle}</View> : null}
      </View>
      {badge}
      {onClose ? (
        <PressScale onPress={onClose} accessibilityLabel={m.native_close()} style={styles.close}>
          <Icon name="X" size={20} color={theme.tokens.text.secondary} />
        </PressScale>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  header: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 52, paddingLeft: theme.base.space[4], paddingRight: theme.base.space[2], paddingVertical: theme.base.space[1], borderBottomWidth: 1 },
  headerWithBack: { paddingLeft: theme.base.space[2] },
  back: { width: 36, height: 44, alignItems: 'center', justifyContent: 'center' },
  titles: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  title: { ...theme.type.heading },
  detailTitle: { fontSize: theme.base.text.base, lineHeight: 22, fontWeight: theme.base.weight.semibold },
  subtitle: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: theme.base.space[1.5] },
  close: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
}));
