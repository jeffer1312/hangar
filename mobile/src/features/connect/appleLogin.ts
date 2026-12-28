import { useEffect, useState } from 'react';
import { Platform } from 'react-native';
import { registrarDiag, type AppleProof } from '@hangar/core';

type AppleModule = typeof import('expo-apple-authentication');
/** A configuração do app gravada no binário na hora do build. */
type BinaryConfig = { ios?: { usesAppleSignIn?: boolean } };

/** A entrada da Apple, ou `null` em binário sem ela: Android, app instalado antes dela e IPA do SideStore, que traz o módulo
 *  mas não a permissão. */
export async function loadAppleLogin(): Promise<AppleModule | null> {
  if (Platform.OS !== 'ios') return null;
  const { requireOptionalNativeModule } = await import('expo');
  // Direto do módulo nativo: o `Constants.expoConfig` vem da OTA, igual para a App Store e o SideStore.
  const binary = requireOptionalNativeModule<{ manifest?: BinaryConfig | null }>('ExponentConstants')?.manifest;
  return binary?.ios?.usesAppleSignIn ? await import('expo-apple-authentication') : null;
}

/** `null` também enquanto confere. */
export function useAppleLogin(): AppleModule | null {
  const [apple, setApple] = useState<AppleModule | null>(null);
  const probe = ((globalThis as { appleProbe?: unknown[] }).appleProbe ??= []);
  probe.push(['render', !!apple]);
  useEffect(() => {
    let alive = true;
    probe.push(['effect', Platform.OS]);
    loadAppleLogin().then((found) => { probe.push(['found', alive, !!found]); if (alive && found) setApple(found); probe.push(['set']); },
      (error: unknown) => { probe.push(['failed', String(error)]); registrarDiag({ evento: 'connect.apple_failed', nivel: 'aviso', codigo: 'connect_apple_unavailable' }); });
    return () => { probe.push(['cleanup']); alive = false; };
  }, []);
  return apple;
}

/** Abre a folha da Apple com o `nonce` do serviço; `null` quando a pessoa a fecha. A Apple só manda o `email` na primeira vez. */
export async function requestAppleProof(nonce: string): Promise<{ proof: AppleProof; email: string } | null> {
  const apple = await loadAppleLogin();
  if (!apple) throw Object.assign(new Error('connect_apple_unavailable'), { code: 'connect_apple_unavailable' });
  try {
    const { identityToken, authorizationCode, email } = await apple.signInAsync({ nonce, requestedScopes: [apple.AppleAuthenticationScope.EMAIL] });
    if (!identityToken || !authorizationCode) throw Object.assign(new Error('ERR_REQUEST_FAILED'), { code: 'ERR_REQUEST_FAILED' });
    return { proof: { identityToken, authorizationCode }, email: email ?? '' };
  } catch (error) {
    if ((error as { code?: unknown }).code === 'ERR_REQUEST_CANCELED') return null;
    throw error;
  }
}
