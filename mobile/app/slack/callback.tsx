import { useEffect, useRef } from 'react';
import { View } from 'react-native';
import { useLocalSearchParams, useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { integrationErrorText } from '../../src/features/integrations/errors';
import { finishPendingOAuth } from '../../src/stores/oauthPending';
import { useServers } from '../../src/stores/servers';
import { Screen } from '../../src/ui/Screen';
import { toast } from '../../src/ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';
import { SPACE } from '../../src/theme/scale';

const one = (value: string | string[] | undefined) => (typeof value === 'string' ? value : undefined);

/** Retorno do login pelo app (`hangar://slack/callback`): repassa ao servidor do login e volta para Integrações. */
export default function OAuthCallbackRoute() {
  const params = useLocalSearchParams<{ state?: string; code?: string; error?: string }>();
  const router = useRouter();
  const ready = useServers((s) => s.ready);
  const started = useRef(false);

  useEffect(() => {
    // Na subida a frio a lista de servidores ainda vem do cofre.
    if (!ready || started.current) return;
    started.current = true;
    const request = { state: one(params.state), code: one(params.code), error: one(params.error) };
    void finishPendingOAuth(request, useServers.getState().servers)
      .catch((e: unknown) => ({ kind: 'failed' as const, reason: integrationErrorText(e) }))
      .then((result) => {
        if (result.kind === 'done') toast.ok(m.integrations_oauth_callback_done());
        else toast.erro(result.kind === 'expired' ? m.integrations_oauth_callback_expired()
          : m.integrations_oauth_callback_failed({ reason: result.reason }));
        // Quem abriu o login estava em Integrações: volta para lá; aberto a frio, entra pela lista.
        if (router.canGoBack()) router.back();
        else { router.replace('/'); router.push('/config/integrations'); }
      });
  }, [ready, params.state, params.code, params.error, router]);

  return <Screen><View style={styles.content}><InfoNotice text={m.integrations_oauth_callback_working()} /></View></Screen>;
}

const styles = StyleSheet.create({ content: { padding: SPACE[4] } });
