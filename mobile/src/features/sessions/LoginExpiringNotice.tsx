import { Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import type { LoginExpiringAccount, Server } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useNow } from '../../ui/useNow';
import { LoginExpiringAction, LoginExpiringLines } from './LoginExpiringParts';
import { noticeStyles as styles } from './noticeStyles';

// As horas restantes mudam sem evento novo: o relógio redesenha a cada minuto.
const TICK_MS = 60_000;

// Some quando o evento `login_expiring` da máquina chega com a lista vazia (login refeito).
export function LoginExpiringNotice({ server, accounts }: { server: Server; accounts: LoginExpiringAccount[] }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const now = useNow(true, TICK_MS);

  // A tela de Contas mostra a máquina ativa.
  const open = () => {
    useServers.getState().setActive(server.id);
    router.push('/config/contas' as never);
  };

  return (
    <View style={styles.box}>
      {/* Os avisos ficam juntos fora do grupo da máquina: o nome diz qual Contas o botão abre. */}
      <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{server.label}</Text>
      <LoginExpiringLines accounts={accounts} now={now} />
      <LoginExpiringAction onPress={open} />
    </View>
  );
}
