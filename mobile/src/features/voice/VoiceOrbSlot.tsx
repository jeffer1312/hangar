import { Suspense, lazy } from 'react';
import { useVoiceOrb } from './voiceOrbStore';

// O desenho e a chamada só carregam quando há conversa por voz: a tela paga apenas a assinatura.
const ScreenOrbDock = lazy(() => import('./VoiceOrbDock').then((x) => ({ default: x.ScreenOrbDock })));
const RootOrbDock = lazy(() => import('./VoiceOrbDock').then((x) => ({ default: x.RootOrbDock })));

/** Altura da orbe em uma linha, com o teclado aberto. */
export const VOICE_ORB_COMPACT = 48;
/** O máximo que a orbe inteira ocupa: com o aviso do que não foi feito e os botões dele. */
export const VOICE_ORB_TALL = 230;

/** Se a orbe está ocupando lugar acima do campo. */
export const useVoiceOrbShown = (): boolean => useVoiceOrb((s) => s.look !== null);

/** Acima do campo das telas que têm um. Entra no fluxo: a lista ou a conversa cede a altura. `tight`: a tela só tem lugar para uma linha. */
export function VoiceOrbSlot({ tight = false }: { tight?: boolean }) {
  return useVoiceOrbShown() ? <Suspense fallback={null}><ScreenOrbDock tight={tight} /></Suspense> : null;
}

/** No pé do app, para as telas sem campo próprio. */
export function VoiceOrbRootSlot() {
  const shown = useVoiceOrb((s) => s.look !== null && s.place === 'root');
  return shown ? <Suspense fallback={null}><RootOrbDock /></Suspense> : null;
}
