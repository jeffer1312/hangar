import { useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { currentWeek, pastWeeks, relativeChange, signedNumber, tokensText, weekAt, weekPace, weekPickCount, weekPickLabel, weekPickPhrase, weekVerdict, type CostsWeekAccount, type WeekPoint } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { useTourAnchor } from '../tour/TourAnchor';
import { RADIUS, SPACE } from '../../theme/scale';
import { CostsPage } from './CostsPage';
import { useCosts } from './CostsModel';
import { DuoBar, IconChip, Panel, Picker, Pill, Ring } from './CostsVisuals';
import { Action, Copy, number } from './ReportUI';
import { dayAndTime, dayMonth, span, useTone, weekAccountName, weekday, WeekAccount } from './WeekLimit';

export function CostsWeekTab() {
  const { week } = useCosts();
  return <CostsPage title={m.mobile_costs_tab_week()} report={false}>
    {!week.server ? <Copy muted>{m.custos_limite_vazio()}</Copy> : <>
      <WeekCompare />
      <AccountLimits />
      {week.left.length > 0 && <Copy muted>{m.custos_limite_fora({ maquinas: week.left.join(', ') })}</Copy>}
      {week.leftAccounts.length > 0 && <Copy muted>{m.custos_limite_contas_fora({ contas: week.leftAccounts.join(', ') })}</Copy>}
    </>}
  </CostsPage>;
}

function WeekStatus() {
  const { week } = useCosts();
  const { theme } = useUnistyles();
  if (week.load.status === 'loading') return <Copy muted>{m.custos_limite_carregando()}</Copy>;
  if (week.load.status === 'warming') return <><Copy muted>{m.custos_limite_aquecendo()}</Copy><Action label={m.config_server_tentar_de_novo()} onPress={week.retry} /></>;
  if (week.load.status === 'error') return <><Text style={{ color: theme.tokens.status.warning, fontSize: theme.base.text.sm }}>{week.load.message}</Text><Action label={m.config_server_tentar_de_novo()} onPress={week.retry} /></>;
  return <Copy muted>{m.custos_limite_vazio()}</Copy>;
}

/** "Esta semana ×": a conclusão primeiro (quanto rendeu cada 1%), depois cada medida contra a semana escolhida. */
function WeekCompare() {
  const { week, renewal, money } = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const [pick, setPick] = useState(0);
  const [chosen, setChosen] = useState<string | null>(null);
  const withHistory = week.accounts.filter((account) => account.comparar);
  // A conta comparada: a da renovação aberta, a escolhida aqui ou a primeira que veio com as semanas anteriores.
  const account = week.accounts.find((item) => item.id === (renewal?.identidade ?? chosen)) ?? withHistory[0] ?? week.accounts[0];
  const title = m.custos_semana_titulo();
  if (!account) return <Panel title={title} icon="TrendingUp" tone={sc.accent}><WeekStatus /></Panel>;
  const list = pastWeeks(account);
  if (!list.length) return <Panel title={title} icon="TrendingUp" tone={sc.accent}><Copy muted>{m.custos_semana_sem_servidor()}</Copy></Panel>;
  const now = Date.now() / 1000;
  const cur = currentWeek(account, now);
  const count = list.length;
  const at = weekAt(list, pick);
  const other = at.point!;
  const label = weekPickLabel(at.pick, count);
  const verdict = weekVerdict(cur, other, weekPickPhrase(at.pick, count));
  const options = Array.from({ length: weekPickCount(list) }, (_, index) => {
    const point = weekAt(list, index).point!;
    return { key: String(index), label: weekPickLabel(index, count), detail: `${point.pct === null ? m.custos_semana_sem_pct() : `${number(point.pct)}%`} · ${tokensText(point.fresh)} · ${money(point.cost)}` };
  });
  const tone = (delta: number | null) => delta === null || Math.abs(delta) <= 0.5 ? sc.muted : delta > 0 ? theme.tokens.status.error : theme.tokens.status.success;
  const elapsed = Math.max(0, cur.end - cur.start);
  const sub = at.pick < count
    ? m.custos_semana_mesmo_ponto({ tempo: span(elapsed), esta: dayAndTime(cur.start), de: dayAndTime(other.start), ate: dayAndTime(other.end) })
    : m.custos_semana_mesmo_ponto_media({ tempo: span(elapsed), n: count });
  const yieldTone = verdict.ratio === null ? sc.muted : verdict.ratio < -5 ? theme.tokens.status.error : verdict.ratio > 5 ? theme.tokens.status.success : sc.muted;
  return <Panel title={title} icon="TrendingUp" tone={sc.accent}>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[2] }}>
      <Picker label={title} value={String(at.pick)} options={options} onChange={(key) => setPick(Number(key))} />
      {!renewal && withHistory.length > 1 && <Picker label={m.custos_menu_limite()} value={account.id} options={withHistory.map((item) => ({ key: item.id, label: weekAccountName(item) }))} onChange={setChosen} />}
    </View>
    <Copy muted>{sub}</Copy>
    {verdict.mine !== null && <View accessible style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3], padding: SPACE[3], borderRadius: RADIUS.md, backgroundColor: withAlpha(yieldTone, 0.08) }}>
      <IconChip name={verdict.ratio !== null && verdict.ratio < -5 ? 'TrendingDown' : verdict.ratio !== null && verdict.ratio > 5 ? 'TrendingUp' : 'Equal'} color={yieldTone} size={36} />
      <View style={{ flex: 1, gap: SPACE[0.5] }}>
        <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{m.custos_semana_rendeu_titulo()}</Text>
        <Text numberOfLines={1} adjustsFontSizeToFit style={{ color: sc.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{tokensText(verdict.mine)}</Text>
        {verdict.theirs !== null && <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{`${label}: ${tokensText(verdict.theirs)}`}</Text>}
      </View>
      {verdict.ratio !== null && <Pill icon={verdict.ratio < 0 ? 'TrendingDown' : 'TrendingUp'} text={verdict.ratio < 0 ? m.custos_semana_rendeu_menos({ n: number(Math.abs(verdict.ratio)) }) : m.custos_semana_rendeu_mais({ n: number(Math.abs(verdict.ratio)) })} color={yieldTone} />}
    </View>}
    <Text style={{ color: sc.text, fontSize: theme.base.text.sm, lineHeight: 21 }}>{verdict.sentence}</Text>
    <View style={{ gap: SPACE[1] }}>
      {cur.pct !== null && <Measure icon="Gauge" color={theme.tokens.status.warning} name={m.custos_semana_unid_pct()} value={`${number(cur.pct)}%`}
        delta={other.pct === null ? null : { text: `${signedNumber(cur.pct - other.pct)} ${m.custos_semana_pts_curto()}`, color: tone(cur.pct - other.pct) }}
        mine={cur.pct} theirs={other.pct ?? 0} index={0} />}
      <Measure icon="Layers" color={sc.accent} name={m.custos_semana_tokens_novos()} value={tokensText(cur.fresh)} delta={change(cur, other, 'fresh', tone)} mine={cur.fresh} theirs={other.fresh} index={1} />
      <Measure icon="CircleDollarSign" color={theme.tokens.status.success} name={m.custos_semana_estimativa()} value={money(cur.cost)} delta={change(cur, other, 'cost', tone)} mine={cur.cost} theirs={other.cost} index={2} />
    </View>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', columnGap: SPACE[4], rowGap: SPACE[1] }}>
      <Legend color={sc.accent} text={m.custos_semana_esta()} />
      <Legend color={sc.faint} text={m.mobile_costs_same_point({ rotulo: label })} />
    </View>
    {week.away.length > 0 && <Copy muted>{m.custos_semana_fora({ maquinas: week.away.join(', ') })}</Copy>}
  </Panel>;
}

function change(cur: WeekPoint, other: WeekPoint, key: 'fresh' | 'cost', tone: (delta: number | null) => string) {
  const delta = relativeChange(cur[key], other[key]);
  return delta === null ? null : { text: `${signedNumber(delta)}%`, color: tone(delta) };
}

function Measure({ icon, color, name, value, delta, mine, theirs, index }: { icon: IconName; color: string; name: string; value: string; delta: { text: string; color: string } | null; mine: number; theirs: number; index: number }) {
  const sc = useSettingsColors();
  const { theme } = useUnistyles();
  return <View accessible accessibilityLabel={[name, value, delta?.text].filter(Boolean).join(', ')} style={{ gap: SPACE[1.5], paddingVertical: SPACE[2], borderTopWidth: index ? 1 : 0, borderColor: sc.border }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
      <IconChip name={icon} color={color} size={24} />
      <Text numberOfLines={1} style={{ flex: 1, color: sc.muted, fontSize: theme.base.text.xs }}>{name}</Text>
      <Text style={{ color: sc.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{value}</Text>
      {delta && <Pill text={delta.text} color={delta.color} />}
    </View>
    <DuoBar mine={mine} theirs={theirs} color={color} delay={index * 80} />
  </View>;
}

function Legend({ color, text }: { color: string; text: string }) {
  const sc = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
    <View style={{ width: 9, height: 9, borderRadius: RADIUS.xs, backgroundColor: color }} />
    <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{text}</Text>
  </View>;
}

/** O limite de cada conta numa linha: anel, quando renova e um selo; o toque abre o detalhe da conta. */
function AccountLimits() {
  const { week, showRenewal } = useCosts();
  const { theme } = useUnistyles();
  const anchor = useTourAnchor(week.server ? 'costs-week-limit' : null);
  const [open, setOpen] = useState<string | null>(null);
  const now = Date.now() / 1000;
  return <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false}>
    <Panel title={m.mobile_costs_each_account()} icon="Gauge" tone={theme.tokens.status.warning}>
      {!week.accounts.length && <WeekStatus />}
      {[...week.accounts].sort((a, b) => b.pct - a.pct).map((account, index) => <View key={account.id} style={{ gap: SPACE[3] }}>
        <AccountRow account={account} now={now} expanded={open === account.id} onPress={() => setOpen(open === account.id ? null : account.id)} />
        {open === account.id && <WeekAccount account={account} cash={week.cash} now={now} machines={week.machines} onRenewal={showRenewal} anchored={index === 0} />}
      </View>)}
    </Panel>
  </View>;
}

function AccountRow({ account, now, expanded, onPress }: { account: CostsWeekAccount; now: number; expanded: boolean; onPress: () => void }) {
  const sc = useSettingsColors();
  const { theme } = useUnistyles();
  const tone = useTone(account.pct);
  const pace = weekPace(account, now);
  const pill = account.pct >= 100 ? { text: m.custos_limite_acabou(), color: theme.tokens.status.error }
    : pace.full !== null ? { text: m.mobile_costs_pill_ends({ dia: weekday(pace.full) }), color: theme.tokens.status.warning }
      : { text: m.mobile_costs_pill_slack(), color: theme.tokens.status.success };
  const source = account.provedor === 'claude' ? '' : `${account.provedor === 'codex' ? 'Codex' : account.provedor} · `;
  const renews = `${source}${m.custos_limite_renova_em({ quando: dayMonth(account.reset_ts) })}`;
  return <Pressable accessibilityRole="button" accessibilityLabel={`${weekAccountName(account)}: ${number(account.pct)}%. ${pill.text}. ${renews}`} accessibilityState={{ expanded }}
    onPress={() => { haptic.selection(); onPress(); }}
    style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[3], paddingVertical: SPACE[1] }}>
    <Ring size={44} fraction={account.pct / 100} color={tone} value={number(account.pct)} label={m.custos_limite_usado()} />
    <View style={{ flex: 1, gap: SPACE[0.5] }}>
      <Text numberOfLines={1} style={{ color: sc.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{weekAccountName(account)}</Text>
      <Text numberOfLines={1} style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{renews}</Text>
    </View>
    <Pill text={pill.text} color={pill.color} />
    <Icon name={expanded ? 'ChevronDown' : 'ChevronRight'} size={16} color={sc.muted} />
  </Pressable>;
}
