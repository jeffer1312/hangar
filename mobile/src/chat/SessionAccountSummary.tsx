import { useEffect, useState } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { cotaDoModeloAgy, getCredentialsForServer, resumoCota, type Credencial, type Server } from '@hangar/core';
import { ProviderGlyph } from '../ui/ProviderGlyph';
import { sessionCredential, type AccountSession } from './sessionAccountOptions';
import * as m from '@hangar/core/src/paraglide/messages';

export function SessionAccountSummary({ server, session, label, onPress }: {
  server: Server; session: AccountSession; label: string; onPress?: () => void;
}) {
  const { theme } = useUnistyles();
  const [state, setState] = useState<{ loading: boolean; credential?: Credencial; error?: string }>({ loading: true });
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    setState({ loading: true });
    const request = session.engine ? getCredentialsForServer(server, false, undefined, true) : getCredentialsForServer(server);
    void request.then(credentials => {
      if (active) setState({ loading: false, credential: sessionCredential(session, credentials) });
    }).catch(error => {
      if (active) setState({ loading: false, error: error instanceof Error ? error.message : m.native_invalid_response() });
    });
    return () => { active = false; };
  }, [server, session.conta, session.config_dir, session.codex_home, session.codex_account, session.engine, session.engine_account, session.engine_binding, retry]);
  const credential = state.credential;
  const noBinding = credential?.cliproxy && !session.engine_account;
  // No Antigravity a sessão vê só o grupo de modelos dela (Gemini ou Claude/GPT).
  const cota = credential?.cota && credential.tipo === 'antigravity' ? cotaDoModeloAgy(credential.cota, session.model) : credential?.cota;
  const quota = !noBinding && cota ? resumoCota({ ...cota, id: credential!.id }) : '';
  const accountName = noBinding ? m.cliproxy_no_bound_account() : credential?.apelido || credential?.nome || label;
  const detail = state.loading ? m.comum_carregando() : state.error ? m.conta_erro_listar({ erro: state.error }) : quota || m.conta_cota_sem_leitura();
  const content = <>
    <View style={styles.avatar}><ProviderGlyph provider={session.provider ?? 'claude'} size={23} inline /></View>
    <View style={styles.body}>
      <Text style={styles.name}>{accountName}</Text>
      {state.loading ? <ActivityIndicator size="small" color={theme.tokens.text.muted} />
        : <Text style={styles.quota}>{detail}</Text>}
    </View>
    {onPress ? <View style={styles.switch}><Text style={styles.switchText}>{m.mobile_account_switch_short()}</Text></View> : null}
  </>;
  return <View>
    {onPress ? <Pressable accessibilityRole="button" accessibilityLabel={m.accounts_switch_title()} accessibilityValue={{ text: `${accountName}, ${detail}` }} onPress={onPress}
      style={({ pressed }) => [styles.row, pressed && styles.pressed]}>{content}</Pressable>
      : <View style={styles.row}>{content}</View>}
    {state.error ? <Pressable accessibilityRole="button" accessibilityLabel={m.native_retry()} onPress={() => setRetry(n => n + 1)} style={styles.retry}>
      <Text style={styles.quota}>{m.native_retry()}</Text>
    </Pressable> : null}
  </View>;
}
const styles = StyleSheet.create(theme => ({
  row: { minHeight: 46, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  avatar: { width: 46, height: 46, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  body: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  quota: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  switch: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  switchText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  pressed: { opacity: 0.7 },
  retry: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[4] },
}));
