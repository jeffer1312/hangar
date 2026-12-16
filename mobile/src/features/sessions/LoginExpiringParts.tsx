import { Pressable, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { loginExpiringText, type LoginExpiringAccount } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { noticeStyles as styles } from './noticeStyles';
import * as m from '@hangar/core/src/paraglide/messages';

// Sem store nem rota: a animação da novidade desenha as mesmas peças.
/** O relógio e uma linha por conta; também desenha a animação da novidade. */
export function LoginExpiringLines({ accounts, now }: { accounts: LoginExpiringAccount[]; now: number }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.head}>
      <Icon name="Clock" size={18} color={theme.tokens.status.warning} />
      <View style={styles.headText}>
        {accounts.map((account, index) => (
          <Text key={`${index}:${account.label}`} style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="alert">
            {loginExpiringText(account, now)}
          </Text>
        ))}
      </View>
    </View>
  );
}

export function LoginExpiringAction({ onPress }: { onPress: () => void }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} accessibilityRole="button" style={[styles.button, { backgroundColor: theme.tokens.accent.base }]}>
      <Text style={styles.buttonText}>{m.login_expiring_action()}</Text>
    </Pressable>
  );
}
