import { useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { limitRows, limitUnit, limitVerdict, limitWeekCount, type LimitRow, type LimitUnit, type LimitVerdict } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { useCosts } from './CostsModel';
import { GrowFill, IconChip, Pill, Segmented, COMPARE_MAX, initials } from './CostsVisuals';
import { Action, Copy, compactNumber, number } from './ReportUI';
import { dayAndTime, span, weekAccountName, weekday } from './WeekLimit';

const pct = (value: number) => `${number(value)}%`;

/** A faixa da conclusão: renderam parecido ou quem rendeu menos por 1% do limite. */
export function LimitVerdictBanner({ verdict, week, mixed }: { verdict: LimitVerdict; week: number; mixed: boolean }) {
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const text = verdict.kind === 'similar' ? m.custos_contas_parecido({ pct: pct(verdict.diff) })
    : (week === 0 ? m.custos_contas_menos_agora : m.custos_contas_menos)({ nome: weekAccountName(verdict.row.account), pct: pct(verdict.diff) });
  const color = verdict.kind === 'similar' ? theme.tokens.status.success : theme.tokens.status.error;
  return <View accessible style={{ flexDirection: 'row', gap: SPACE[3], alignItems: 'center', padding: SPACE[3], borderRadius: theme.base.radius.lg, borderWidth: 1, borderColor: withAlpha(color, 0.35), backgroundColor: withAlpha(color, 0.08) }}>
    <IconChip name="Zap" color={color} />
    <View style={{ flex: 1, gap: SPACE[0.5] }}>
      <Text style={{ color: sc.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.bold }}>{text}</Text>
      <Text style={{ color: sc.muted, fontSize: theme.base.text.xs }}>{mixed ? m.custos_contas_sub_misto() : m.custos_contas_sub()}</Text>
    </View>
  </View>;
}

/** Uma conta na semana `week`: a janela, quanto usou até onde chegou e quanto rendeu cada 1%; `percent` é a barra. */
export function LimitAccountRow({ row, week, color, show, percent, index }: { row: LimitRow; week: number; color: string; show: (value: number) => string; percent: number; index: number }) {
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const bad = theme.tokens.status.error, warn = theme.tokens.status.warning;
  const name = weekAccountName(row.account);
  const tag = row.hit !== null ? { text: m.custos_contas_bateu(), color: bad }
    : row.point.pct !== null ? { text: pct(row.point.pct), color: row.point.pct >= 90 ? bad : warn } : null;
  const reach = row.hit !== null ? row.point.pct !== null && row.point.pct > 100 ? m.custos_contas_ate_100_soma({ pct: pct(row.point.pct) }) : m.custos_contas_ate_100()
    : row.point.pct === null ? m.custos_contas_sem_pct()
      : week === 0 ? m.custos_contas_ate_agora({ pct: pct(row.point.pct) }) : m.custos_contas_semana_inteira({ pct: pct(row.point.pct) });
  const until = week === 0 && row.hit === null ? m.custos_contas_agora() : dayAndTime(row.point.end);
  return <View accessible style={{ gap: SPACE[2], paddingVertical: SPACE[3], borderTopWidth: index ? 1 : 0, borderColor: sc.border }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
      <View style={{ width: 34, height: 34, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.16) }}>
        <Text style={{ color, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold }}>{initials(name)}</Text>
      </View>
      <View style={{ flex: 1, minWidth: 0 }}>
        <Text numberOfLines={1} style={{ color: sc.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{name}</Text>
        <Text numberOfLines={1} style={{ color: sc.faint, fontSize: theme.base.text.xxs }}>{m.custos_contas_renova({ dia: weekday(row.account.reset_ts) })}</Text>
      </View>
      {tag && <Pill text={tag.text} color={tag.color} />}
    </View>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: SPACE[2] }}>
      <IconChip name="CalendarClock" color={color} size={24} />
      <Text style={{ color: sc.muted, fontSize: theme.base.text.xs }}>{m.custos_contas_janela({ de: dayAndTime(row.point.start), ate: until })}</Text>
      <Pill text={span(row.point.end - row.point.start)} color={color} />
    </View>
    <View style={{ flexDirection: 'row', justifyContent: 'space-between', alignItems: 'flex-end' }}>
      <View>
        <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{reach}</Text>
        <Text style={{ color: sc.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{show(row.value)}</Text>
      </View>
      <View style={{ alignItems: 'flex-end' }}>
        <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{m.custos_contas_rendeu()}</Text>
        <Text style={{ color: sc.text, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{row.perPct === null ? '—' : show(row.perPct)}</Text>
      </View>
    </View>
    {/* A barra vazia remonta ao encher: o crescimento roda de novo a cada ciclo da novidade. */}
    <View style={{ height: 6, borderRadius: RADIUS.xs, backgroundColor: sc.hover, overflow: 'hidden' }}><GrowFill key={percent > 0 ? 'fill' : 'empty'} percent={percent} color={color} height={6} delay={index * 60} /></View>
  </View>;
}

/** Conta contra conta, cada uma na sua semana: da renovação até bater 100%. */
export function LimitCompare() {
  const { week, money } = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const accounts = week.accounts;
  // Sem escolha ainda, as duas primeiras: a semana pode chegar depois de o modo abrir.
  const [picked, setIds] = useState<string[] | null>(null);
  const ids = picked ?? accounts.slice(0, 2).map((account) => account.id);
  const [pick, setPick] = useState(1);
  const [unit, setUnit] = useState<LimitUnit>('tokens');
  if (!week.server) return <Copy muted>{m.custos_limite_vazio()}</Copy>;
  if (week.load.status === 'loading') return <Copy muted>{m.custos_limite_carregando()}</Copy>;
  if (week.load.status === 'warming') return <><Copy muted>{m.custos_limite_aquecendo()}</Copy><Action label={m.config_server_tentar_de_novo()} onPress={week.retry} /></>;
  if (week.load.status === 'error') return <><Text style={{ color: theme.tokens.status.warning, fontSize: theme.base.text.sm }}>{week.load.message}</Text><Action label={m.config_server_tentar_de_novo()} onPress={week.retry} /></>;
  const count = limitWeekCount(accounts);
  if (!count) return <Copy muted>{m.custos_contas_antigo()}</Copy>;
  const colors = theme.tokens.chart;
  const colorOf = (id: string) => colors[Math.max(0, accounts.findIndex((account) => account.id === id)) % colors.length];
  const chosen = accounts.filter((account) => ids.includes(account.id));
  const week0 = Math.min(pick, count - 1);
  const shown = limitUnit(chosen, unit);
  const mixed = new Set(chosen.map((account) => account.provedor)).size > 1;
  const rows = limitRows(chosen, week0, shown);
  const verdict = limitVerdict(rows);
  const top = Math.max(1e-9, ...rows.map((row) => row.value));
  const show = (value: number) => shown === 'tokens' ? compactNumber(value) : money(value);
  const toggle = (id: string) => setIds(ids.includes(id) ? ids.filter((item) => item !== id) : [...ids, id].slice(0, COMPARE_MAX));
  const weekLabel = (k: number) => k === 0 ? m.custos_contas_semana_atual() : k === 1 ? m.custos_contas_semana_anterior() : m.custos_contas_semana_ha({ n: k });
  return <View style={{ gap: SPACE[3] }}>
    <Copy muted>{m.custos_contas_hint()}</Copy>
    <Segmented label={m.custos_semana()} value={String(week0)} onChange={(key) => setPick(Number(key))}
      options={Array.from({ length: count }, (_, k) => ({ key: String(k), label: weekLabel(k) }))} />
    <Segmented label={m.custos_metrica_diaria()} value={shown} onChange={(key) => setUnit(key as LimitUnit)}
      options={[{ key: 'tokens', label: m.ctx_tokens(), disabled: mixed }, { key: 'cost', label: m.custos_estimativa_api() }]} />
    {verdict && <LimitVerdictBanner verdict={verdict} week={week0} mixed={mixed} />}
    {week.away.length > 0 && <Copy muted>{m.custos_semana_fora({ maquinas: week.away.join(', ') })}</Copy>}
    {week.left.length > 0 && <Copy muted>{m.custos_limite_fora({ maquinas: week.left.join(', ') })}</Copy>}
    {week.leftAccounts.length > 0 && <Copy muted>{m.custos_limite_contas_fora({ contas: week.leftAccounts.join(', ') })}</Copy>}
    {shown === 'cost' && chosen.some((account) => (account.limite?.[week0]?.uso.unpriced ?? 0) > 0) && <Copy muted>{m.custos_limite_sem_preco()}</Copy>}
    {rows.length < 2 && <Copy>{m.custos_contas_marque()}</Copy>}
    {rows.map((row, index) => <LimitAccountRow key={row.account.id} row={row} week={week0} color={colorOf(row.account.id)} show={show} percent={row.value / top * 100} index={index} />)}
    <View accessibilityLabel={m.custos_entidades_comparadas()} style={{ gap: SPACE[0.5] }}>
      {accounts.map((account) => {
        const on = ids.includes(account.id);
        const blocked = !on && ids.length >= COMPARE_MAX;
        const used = account.limite?.[week0]?.pct;
        return <Pressable key={account.id} accessibilityRole="checkbox" accessibilityLabel={weekAccountName(account)} accessibilityState={{ checked: on, disabled: blocked }} disabled={blocked}
          onPress={() => { haptic.selection(); toggle(account.id); }}
          style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[3], paddingHorizontal: SPACE[2], borderRadius: RADIUS.md, opacity: blocked ? 0.45 : 1 }}>
          <Icon name={on ? 'CheckSquare' : 'Square'} size={18} color={on ? colorOf(account.id) : sc.muted} />
          <Text numberOfLines={1} style={{ flex: 1, color: sc.text, fontSize: theme.base.text.sm }}>{weekAccountName(account)}</Text>
          <Text style={{ color: sc.muted, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] }}>{used == null ? '' : pct(used)}</Text>
        </Pressable>;
      })}
    </View>
  </View>;
}
