import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { useUnistyles } from 'react-native-unistyles';
import { DAY, limitRows, limitVerdict, type CostsWeekAccount } from '@hangar/core';
import { LimitAccountRow, LimitVerdictBanner } from '../usage/CostsLimitCompare';
import { compactNumber } from '../usage/ReportUI';
import { useScriptStep } from './scriptStep';
import { SPACE } from '../../theme/scale';

// Roteiro do `custos-limite-contas`: duas contas, cada uma na sua semana até bater 100%; as barras enchem e a
// conclusão diz qual rendeu menos por 1% do limite.
const CYCLE = 6;
const GROW = 0.5;
const VERDICT = 2.2;
const STEPS = [GROW, VERDICT];
// Movimento reduzido: o quadro final, com as barras cheias e a conclusão.
const STILL = VERDICT;

function account(id: string, label: string, start: number, hours: number, fresh: number): CostsWeekAccount {
  const uso = { input: fresh * 0.01, cache_write: fresh * 0.9, output: fresh * 0.09, cache_read: fresh * 30, cost_input: 0, cost_output: 0, cost_cache_write: 0, cost_cache_read: 0 };
  const hit = start + hours * 3600;
  return { id, label, provedor: 'claude', pct: 40, inicio_ts: start + 7 * DAY, reset_ts: start + 14 * DAY, lido_ts: null, uso,
    limite: [{ inicio_ts: start + 7 * DAY, ate_ts: start + 9 * DAY, bateu_ts: null, pct: 40, uso }, { inicio_ts: start, ate_ts: hit, bateu_ts: hit, pct: 100, uso }] };
}

function sample(now: number): CostsWeekAccount[] {
  return [account('work', 'trabalho@exemplo', now - 9.2 * DAY, 101, 64.7e6), account('home', 'pessoal@exemplo', now - 12.4 * DAY, 74, 52.4e6)];
}

export function CostsLimitAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, CYCLE, STILL, useReducedMotion());
  const { theme } = useUnistyles();
  const rows = limitRows(sample(Date.now() / 1000), 1, 'tokens');
  const verdict = limitVerdict(rows);
  const top = Math.max(1e-9, ...rows.map((row) => row.value));
  const colors = theme.tokens.chart;
  return <View style={{ width, gap: SPACE[2] }} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {t >= VERDICT && verdict && <LimitVerdictBanner verdict={verdict} week={1} mixed={false} />}
    {rows.map((row, index) => <LimitAccountRow key={row.account.id} row={row} week={1} color={colors[index % colors.length]} show={compactNumber}
      percent={t >= GROW ? row.value / top * 100 : 0} index={index} />)}
  </View>;
}
