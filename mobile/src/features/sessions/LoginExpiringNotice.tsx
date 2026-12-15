import { useEffect, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { loginExpiringText, type LoginExpiringAccount, type Server } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { noticeStyles as styles } from './KeyringNotice';
import * as m from '@hangar/core/src/paraglide/messages';

// As horas restantes mudam sem evento novo: o relógio redesenha a cada minuto.
const TICK_MS = 60_000;

// Some quando o evento `login_expiring` da máquina chega com a lista vazia (login refeito).
export function LoginExpiringNotice({ server, accounts }: { server: Server; accounts: LoginExpiringAccount[] }) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), TICK_MS);
    return () => clearInterval(timer);
  }, []);

  // A tela de Contas mostra a máquina ativa.
  const open = () => {
    useServers.getState().setActive(server.id);
    router.push('/config/contas' as never);
  };

  return (
    <View style={styles.box}>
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
      <Pressable onPress={open} accessibilityRole="button" style={[styles.button, { backgroundColor: theme.tokens.accent.base }]}>
        <Text style={styles.buttonText}>{m.login_expiring_action()}</Text>
      </Pressable>
    </View>
  );
}
