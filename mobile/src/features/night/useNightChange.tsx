import { lazy, Suspense, useState, type ReactNode } from 'react';
import type { NightChoice } from '@hangar/core';
import { haptic } from '../../ui/haptics';
import { actNight, nightActKey, useNight } from './store';

// A conversa não carrega a folha enquanto ninguém toca em Trocar.
const NightChangeSheet = lazy(() => import('./NightChangeSheet').then((sheet) => ({ default: sheet.NightChangeSheet })));

/** O Trocar de uma escolha: `open` abre a folha e `sheet` é ela, a desenhar junto do botão. */
export function useNightChange(serverId: string | undefined, reportId: string,
  choice: Pick<NightChoice, 'id' | 'question' | 'options' | 'answer' | 'changed_to'>): { open: () => void; sheet: ReactNode } {
  const act = useNight((s) => (serverId ? s.acts[nightActKey(serverId, reportId, choice.id)] : undefined));
  // A folha só monta na primeira abertura; depois fica, para o conteúdo descer junto com ela.
  const [state, setState] = useState<'never' | 'open' | 'closed'>('never');
  const send = (answer: string) => {
    if (!serverId) return;
    void actNight(serverId, { action: 'change', id: reportId, item: choice.id, answer }).then((ok) => {
      if (ok) { haptic.success(); setState('closed'); } else haptic.error();
    });
  };
  return { open: () => setState('open'), sheet: state === 'never' ? null : (
    <Suspense fallback={null}>
      <NightChangeSheet open={state === 'open'} question={choice.question} options={choice.options} answer={choice.answer} changedTo={choice.changed_to}
        busy={act?.state === 'sending'} error={act?.state === 'failed' ? act.error : null} onSend={send} onClose={() => setState('closed')} />
    </Suspense>
  ) };
}
