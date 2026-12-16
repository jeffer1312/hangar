import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { taskWeekdays } from './TaskRow';

// Segunda primeiro; o valor segue domingo = 0, como no servidor.
const ORDER = [1, 2, 3, 4, 5, 6, 0];

/** Os dias da semana como caixas de marcar, das tarefas agendadas e do Assistente. */
export function WeekdayChips({ value, onChange, disabled, label }: {
  value: readonly number[]; onChange: (days: number[]) => void; disabled: boolean; label: string;
}) {
  const c = useSettingsColors();
  const names = taskWeekdays();
  return <View style={styles.days} accessibilityLabel={label}>
    {ORDER.map((day) => {
      const on = value.includes(day);
      return <Pressable key={day} accessibilityRole="checkbox" accessibilityLabel={names[day]} accessibilityState={{ checked: on, disabled }} disabled={disabled}
        onPress={() => onChange(on ? value.filter((d) => d !== day) : [...value, day])}
        style={[styles.day, { borderColor: on ? c.accentText : c.borderStrong, backgroundColor: on ? c.accentDim : 'transparent' }]}>
        <Text style={[styles.dayText, { color: on ? c.accentText : c.muted }]}>{names[day]}</Text>
      </Pressable>;
    })}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  days: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1] },
  day: { minHeight: 44, minWidth: 44, alignItems: 'center', justifyContent: 'center', borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[2] },
  dayText: { fontSize: theme.base.text.xs },
}));
