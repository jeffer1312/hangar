import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { intlLocale, type CostsWeekAccount } from '@hangar/core';
import { Panel } from '../usage/CostsVisuals';
import { WeekAccount } from '../usage/WeekLimit';
import { useScriptStep } from './scriptStep';
import * as m from '../../paraglide/messages';

// Roteiro do `limite-semanal`: o cartão do limite enche ao longo da semana, e cada 1% vale o mesmo uso.
const CYCLE = 6;
const MOMENTS = [{ at: 0, days: 1.5, pct: 18 }, { at: 2, days: 3.5, pct: 41 }, { at: 4, days: 5, pct: 63 }];
const STEPS = MOMENTS.map((moment) => moment.at).filter(Boolean);
// Movimento reduzido: quadro parado no meio da semana.
const STILL = 2;
const DAY = 86400;

const money = (value: number) => new Intl.NumberFormat(intlLocale(), { style: 'currency', currency: 'USD' }).format(value);

function sample(days: number, pct: number, now: number): CostsWeekAccount {
  const start = now - days * DAY;
  return { id: 'sample', label: '', provedor: 'claude', pct, inicio_ts: start, reset_ts: start + 7 * DAY, lido_ts: now,
    uso: { input: 4000 * pct, output: 90000 * pct, cache_write: 880000 * pct, cache_read: 20000000 * pct,
      cost_input: 0.02 * pct, cost_output: 2.25 * pct, cost_cache_write: 2.1 * pct, cost_cache_read: 6 * pct } };
}

export function WeekLimitAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, CYCLE, STILL, useReducedMotion());
  const moment = [...MOMENTS].reverse().find((item) => t >= item.at) ?? MOMENTS[0];
  const now = Date.now() / 1000;
  return <View style={{ width }} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <Panel title={m.custos_limite_titulo()} icon="Gauge">
      <WeekAccount account={sample(moment.days, moment.pct, now)} money={money} now={now} />
    </Panel>
  </View>;
}
