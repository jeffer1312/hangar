import { useEffect, useState } from 'react';
import { RefreshControl } from 'react-native';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { ConnectBoundary } from '../src/features/connect/ConnectBoundary';
import { ConnectLogin } from '../src/features/connect/ConnectLogin';
import { AccountHome } from '../src/features/connect/Entered';
import { useConnect } from '../src/features/connect/connectStore';
import { MachinePage } from '../src/features/machines/MachinePage';
import { Notice } from '../src/features/machines/parts';
import { toast } from '../src/ui/Toast';
import { useGlassHeader } from '../src/ui/glassHeader';
import * as m from '@hangar/core/src/paraglide/messages';

export default function ConnectRoute() {
  const router = useRouter();
  // "Criar conta grátis" da entrada abre direto no formulário de criar.
  const { mode } = useLocalSearchParams<{ mode?: string }>();
  const ready = useConnect((s) => s.ready);
  const signedIn = useConnect((s) => !!s.account);
  const token = useConnect((s) => s.account?.token ?? '');
  const notice = useConnect((s) => s.notice);
  const header = useGlassHeader();
  const [pulling, setPulling] = useState(false);
  // "Já tem conta? Entre com a senha": sai da conta nova e abre direto no formulário.
  const [withPassword, setWithPassword] = useState(false);
  useEffect(() => { void useConnect.getState().load(); }, []);
  // Puxar para baixo relê as máquinas, os aparelhos e o e-mail; a roda some quando as duas leituras terminam.
  const refresh = () => {
    setPulling(true);
    void Promise.allSettled([useConnect.getState().refreshMachines(), useConnect.getState().refreshDevices(), useConnect.getState().refreshEmail()]).then(() => setPulling(false));
  };
  return <>
    {/* A pilha da raiz nasce sem cabeçalho; esta tela abre sem servidor, fora de `/config`. */}
    <Stack.Screen options={header} />
    <MachinePage title={m.connect_title()} refreshControl={signedIn ? <RefreshControl refreshing={pulling} onRefresh={refresh} /> : undefined}>
      <ConnectBoundary resetKey={token}>
        {!ready ? <Notice text={m.comum_carregando()} /> : null}
        {/* Sem conta, o motivo da volta ao login aparece na abertura dele. */}
        {signedIn ? <Notice text={notice} /> : null}
        {ready ? signedIn ? <AccountHome onDone={() => router.replace('/')} onPassword={() => {
          setWithPassword(true);
          useConnect.getState().signOut().catch((e: Error) => toast.erro(e.message));
        }} />
          : <ConnectLogin initialMode={withPassword ? 'login' : mode === 'create' ? 'create' : null} /> : null}
      </ConnectBoundary>
    </MachinePage>
  </>;
}
