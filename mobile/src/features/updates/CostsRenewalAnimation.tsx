import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { DAY, type CostsWeekAccount } from '@hangar/core';
import { RenewalBanner, WeekSummary } from '../usage/WeekLimit';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';
import { SPACE } from '../../theme/scale';

// Roteiro do `custos-desde-renovacao`: o botão da conta no limite semanal e a faixa que ele abre na página de Custos.
const CYCLE = 6;
const PRESS = 2.5;
const STEPS = [PRESS];
// Movimento reduzido: o quadro final, com o botão e a faixa.
const STILL = PRESS;
const LABEL = 'trabalho@exemplo';

function sample(now: number): CostsWeekAccount {
  const start = now - 3.4 * DAY;
  return { id: 'sample', label: LABEL, provedor: 'claude', pct: 58, inicio_ts: start, reset_ts: start + 7 * DAY, lido_ts: now,
    history: [[start + DAY, 17], [start + 2 * DAY, 35], [start + 3 * DAY, 52]],
    uso: { input: 25e3, output: 10.7e6, cache_write: 102e6, cache_read: 2.6e9, cost_input: 0.15, cost_output: 218, cost_cache_write: 761, cost_cache_read: 541 } };
}

export function CostsRenewalAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, CYCLE, STILL, useReducedMotion());
  const now = Date.now() / 1000;
  const account = sample(now);
  return <View style={{ width, gap: SPACE[3] }} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {t >= PRESS && <RenewalBanner label={LABEL} start={account.inicio_ts} />}
    <WeekSummary account={account} now={now} machines={m.custos_limite_maquinas({ n: 2 })} onRenewal={() => {}} />
  </View>;
}
