import { useEffect, useRef } from 'react';
import { View } from 'react-native';
import { useLocalSearchParams, useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { InfoNotice } from '../src/features/config/InfoNotice';
import { useConnect } from '../src/features/connect/connectStore';
import { Screen } from '../src/ui/Screen';
import { toast } from '../src/ui/Toast';
import { SPACE } from '../src/theme/scale';
import * as m from '@hangar/core/src/paraglide/messages';

const one = (value: string | string[] | undefined) => (typeof value === 'string' ? value : undefined);

/** Retorno do Google (`hangar://connect-login`): conclui a entrada ou o vínculo aberto neste aparelho e volta para a tela que pediu. */
export default function ConnectLoginRoute() {
  const params = useLocalSearchParams<{ code?: string; error?: string }>();
  const router = useRouter();
  const handled = useRef<string | null>(null);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    const request = { code: one(params.code), error: one(params.error) };
    const key = request.code ?? request.error ?? '';
    if (handled.current === key) return;
    handled.current = key;
    void useConnect.getState().finishGoogle(request)
      .catch((e: Error) => { toast.erro(e.message); })
      .then(() => {
        // Fora da tela, voltar fecharia a tela de baixo.
        if (!mounted.current) return;
        // Aberto a frio não há entrada embaixo: a conta aberta tem a tela dela.
        if (router.canGoBack()) router.back();
        else router.replace((useConnect.getState().account ? '/connect' : '/login') as never);
      });
  }, [params.code, params.error, router]);

  return <Screen><View style={styles.content}><InfoNotice text={m.comum_carregando()} /></View></Screen>;
}

const styles = StyleSheet.create({ content: { padding: SPACE[4] } });
