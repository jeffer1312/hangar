import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { localeAtual, type CostsWeekAccount } from '@hangar/core';
import { WeekSpend, WeekSummary } from '../usage/WeekLimit';
import { DAY, cashFormatter } from '../usage/week-model';
import { useScriptStep } from './scriptStep';
import * as m from '../../paraglide/messages';
import { SPACE } from '../../theme/scale';

// Roteiro do `limite-semanal`: a cota enche ao longo da semana até a previsão dizer que acaba antes de renovar.
const CYCLE = 6;
const MOMENTS = [{ at: 0, days: 0.7, pct: 18 }, { at: 2, days: 1.6, pct: 41 }, { at: 4, days: 2.6, pct: 70 }];
const STEPS = MOMENTS.map((moment) => moment.at).filter(Boolean);
// Movimento reduzido: o quadro final, o do mock aprovado.
const STILL = 4;

// Números do mock aprovado (70% da cota), em USD; os outros momentos escalam pela porcentagem.
function sample(days: number, pct: number, now: number): CostsWeekAccount {
  const start = now - days * DAY;
  const k = pct / 70;
  const count = Math.max(2, Math.round(days * 4));
  const historico = Array.from({ length: count }, (_, index): [number, number] => {
    const share = (index + 1) / (count + 1);
    return [start + days * DAY * share, Math.round(pct * share ** 1.2)];
  });
  return { id: 'sample', label: 'Felizardo', provedor: 'claude', pct, inicio_ts: start, reset_ts: start + 7 * DAY, lido_ts: now, historico,
    uso: { input: 30e3 * k, output: 12.9e6 * k, cache_write: 123.7e6 * k, cache_read: 3.1e9 * k,
      cost_input: 0.19 * k, cost_output: 263.8 * k, cost_cache_write: 921.3 * k, cost_cache_read: 655.3 * k } };
}

export function WeekLimitAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, CYCLE, STILL, useReducedMotion());
  const moment = [...MOMENTS].reverse().find((item) => t >= item.at) ?? MOMENTS[0];
  const now = Date.now() / 1000;
  const account = sample(moment.days, moment.pct, now);
  return <View style={{ width, gap: SPACE[3] }} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <WeekSummary account={account} now={now} machines={m.custos_limite_maquinas({ n: 2 })} />
    <WeekSpend account={account} cash={cashFormatter(localeAtual() === 'pt' ? 5.3 : null)} />
  </View>;
}
