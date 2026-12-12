import { ActivityIndicator, Pressable, Text } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { useTourAnchor } from '../features/tour/TourAnchor';
import { superficie } from '../theme/superficie';
import { Icon } from '../ui/Icon';

export function OwnMessagesPill({ onPress, disabled = false, loading = false, tour = false }: {
  onPress: () => void;
  disabled?: boolean;
  loading?: boolean;
  tour?: boolean;
}) {
  const { theme } = useUnistyles();
  const anchor = useTourAnchor(tour ? 'my-messages' : null);
  return <Pressable {...anchor} onPress={onPress} disabled={disabled || loading}
    accessibilityRole="button" accessibilityLabel={m.native_my_messages()} accessibilityHint={m.native_my_messages_hint()}
    accessibilityState={{ disabled: disabled || loading, busy: loading }}
    style={[styles.pill, disabled && styles.disabled]}>
    {loading ? <ActivityIndicator size="small" color={theme.tokens.text.secondary} />
      : <Icon name="ChevronUp" size={16} color={theme.tokens.text.secondary} />}
    <Text style={styles.label}>{m.native_my_messages()}</Text>
  </Pressable>;
}

const styles = StyleSheet.create(theme => ({
  pill: {
    minHeight: 44, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full,
    flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2],
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.9),
  },
  label: { ...theme.type.label, color: theme.tokens.text.secondary },
  disabled: { opacity: 0.45 },
}));
