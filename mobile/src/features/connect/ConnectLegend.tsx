import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { Icon } from '../../ui/Icon';
import { legendText, type LegendPart } from './connectStore';

/** Cidade com o pino, ponto de ligado/desligado e tempos, separados por "·". */
function Legend({ parts }: { parts: LegendPart[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={styles.legend}>
    {parts.map((part, i) => {
      const color = part.dot === 'on' ? theme.tokens.status.success : c.muted;
      return <View key={i} style={styles.legendPart}>
        {part.dot ? <View style={[styles.dot, { backgroundColor: part.dot === 'on' ? color : c.faint }]} /> : null}
        {part.text ? <Text style={[styles.legendText, { color }]}>{part.text}</Text> : null}
        {part.city ? <><Icon name="MapPin" size={12} color={c.muted} /><Text style={[styles.legendText, { color: c.text }]}>{part.city}</Text></> : null}
        {/* O separador fica no fim do pedaço: quebrando a linha, ele não abre a seguinte. */}
        {i < parts.length - 1 ? <Text style={[styles.legendText, { color: c.muted }]}>·</Text> : null}
      </View>;
    })}
  </View>;
}

/** Legenda e o mesmo texto para o leitor de tela, prontos para o `MachineRow`. */
export const legendProps = (parts: LegendPart[]) => ({ meta: parts.length ? <Legend parts={parts} /> : undefined, metaLabel: legendText(parts) });

const styles = StyleSheet.create((theme) => ({
  legend: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', columnGap: theme.base.space[1], rowGap: theme.base.space[0.5] },
  legendPart: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  legendText: { fontSize: theme.base.text.xs, lineHeight: 19 },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
}));
