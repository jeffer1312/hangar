import { useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { currentWeek, pastWeeks, relativeChange, signedNumber, summedWeek, tokensText, weekAt, weekPace, weekPickCount, weekPickLabel, weekPickPhrase, weekReset, weekVerdict, type CostsWeekAccount, type WeekPoint } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { useTourAnchor } from '../tour/TourAnchor';
import { RADIUS, SPACE } from '../../theme/scale';
import { CostsPage } from './CostsPage';
import { useCosts } from './CostsModel';
import { GrowFill, IconChip, Panel, Picker, Pill, Ring, Segmented } from './CostsVisuals';
import { WeekBars, WeekLines, type WeekBar } from './CostsWeekChart';
import { Action, compactNumber, Copy, number } from './ReportUI';
import { dayMonth, span, useTone, weekAccountName, weekday, WeekAccount } from './WeekLimit';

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

/** "Esta semana ×": a conclusão primeiro, o gráfico das duas semanas e cada medida com os dois números. */
function WeekCompare() {
  const { week, renewal, money, moneyShort, usdBrl } = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const [pick, setPick] = useState(0);
  const [chosen, setChosen] = useState<string | null>(null);
  const [unit, setUnit] = useState<'pct' | 'tokens' | 'cost' | null>(null);
  const withHistory = week.accounts.filter((account) => account.comparar);
  // A conta comparada: a da renovação aberta, a escolhida aqui ou a primeira que veio com as semanas anteriores.
  const account = week.accounts.find((item) => item.id === (renewal?.identidade ?? chosen)) ?? withHistory[0] ?? week.accounts[0];
  const title = m.custos_semana_titulo();
  if (!account) return <Panel title={title} icon="TrendingUp" tone={sc.accent}><WeekStatus /></Panel>;
  const list = pastWeeks(account);
  if (!list.length) return <Panel title={title} icon="TrendingUp" tone={sc.accent}><Copy muted>{m.custos_semana_sem_servidor()}</Copy></Panel>;
  const now = Date.now() / 1000;
  const cur = currentWeek(account, now);
  const reset = weekReset(account);
  const count = list.length;
  const at = weekAt(list, pick);
  const other = at.point!;
  const label = weekPickLabel(at.pick, count);
  const phrase = weekPickPhrase(at.pick, count);
  const verdict = weekVerdict(cur, other, phrase);
  const signedPct = (delta: number | null) => delta === null ? '—' : `${signedNumber(delta)}%`;
  const options = Array.from({ length: weekPickCount(list) }, (_, index) => {
    const point = weekAt(list, index).point!;
    return { key: String(index), label: weekPickLabel(index, count), detail: point.pct !== null && cur.pct !== null
      ? `${signedNumber(cur.pct - point.pct)} ${m.custos_semana_pts_curto()}` : `${signedPct(relativeChange(cur.fresh, point.fresh))} ${m.ctx_tokens()}` };
  });
  const tone = (delta: number | null) => delta === null || Math.abs(delta) <= 0.5 ? sc.muted : delta > 0 ? theme.tokens.status.error : theme.tokens.status.success;
  const accountPicker = !renewal && withHistory.length > 1;
  // Sem a % guardada da semana comparada, a linha teria um lado só: começa em tokens, que toda semana tem.
  const shown = unit ?? (other.pct === null ? 'tokens' : 'pct');
  const amount = (point: WeekPoint) => shown === 'cost' ? point.cost : point.fresh;
  const amountText = (point: WeekPoint) => shown === 'cost' ? moneyShort(point.cost) : compactNumber(point.fresh);
  // A linha é a média das barras desenhadas; com a média escolhida, é a mesma dos números embaixo.
  const mean = list.length < 2 ? null : at.pick === count ? amount(other) : list.reduce((sum, point) => sum + amount(point), 0) / count;
  const bars: WeekBar[] = [
    ...list.map((point, index) => ({ key: String(index), label: index === 0 ? m.mobile_costs_bar_last() : m.mobile_costs_bar_ago({ n: index + 1 }), name: weekPickLabel(index, count),
      value: amount(point), text: amountText(point), picked: index === at.pick, onPick: () => setPick(index) })).reverse(),
    { key: 'now', label: m.mobile_costs_bar_this(), name: m.custos_semana_esta(), value: amount(cur), text: amountText(cur), current: true },
  ];
  return <Panel title={title} icon="TrendingUp" tone={sc.accent} beside={<Picker compact label={title} title={m.mobile_costs_compare_with()} value={String(at.pick)} options={options} onChange={(key) => setPick(Number(key))} />}>
    <View style={{ gap: SPACE[1] }}>
      {accountPicker ? <Picker compact label={m.custos_menu_limite()} title={m.mobile_costs_account()} value={account.id} options={withHistory.map((item) => ({ key: item.id, label: weekAccountName(item), detail: `${number(item.pct)}%` }))} onChange={setChosen} />
        : <Text style={{ color: sc.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{weekAccountName(account)}</Text>}
      <Text style={{ color: sc.muted, fontSize: theme.base.text.xs }}>{m.mobile_costs_week_point({ tempo: span(Math.max(0, cur.end - cur.start)) })}</Text>
    </View>
    {verdict.ratio !== null ? <Yield mine={verdict.mine!} theirs={verdict.theirs!} ratio={verdict.ratio} label={label} sentence={verdict.sentence} />
      : <UsageChange delta={relativeChange(cur.fresh, other.fresh)} cur={cur} other={other} phrase={phrase} />}
    <Segmented label={m.custos_metrica_diaria()} value={shown} onChange={(key) => setUnit(key as typeof shown)}
      options={[{ key: 'pct', label: m.custos_semana_unid_pct() }, { key: 'tokens', label: m.ctx_tokens() }, { key: 'cost', label: usdBrl === null ? 'US$' : 'R$' }]} />
    {shown === 'pct' ? <>
      <WeekLines key={account.id} account={summedWeek(account)} now={now} other={other} history={account.comparar?.semanas[at.pick]?.history ?? []} label={label} resets={(account.resets ?? []).map(([ts]) => ts)} />
      {other.pct === null && <Copy muted>{m.custos_semana_sem_pct_nota({ quando: dayMonth(account.reset_ts) })}</Copy>}
    </> : <WeekBars key={`${account.id}:${shown}`} bars={bars} mean={mean === null ? null : { value: mean, text: shown === 'cost' ? moneyShort(mean) : compactNumber(mean) }} />}
    <View>
      <Measure icon="Clock" tint={theme.tokens.status.warning} name={m.custos_semana_unid_pct()} now={cur.pct === null ? null : { value: cur.pct, text: `${number(cur.pct)}%` }} then={other.pct === null ? null : { value: other.pct, text: `${number(other.pct)}%` }}
        delta={cur.pct === null || other.pct === null ? null : { text: `${signedNumber(cur.pct - other.pct)} ${m.custos_semana_pts_curto()}`, color: tone(cur.pct - other.pct) }} index={0} note={reset && m.custos_reset_soma({ antes: `${number(reset.before)}%`, depois: `${number(reset.after)}%` })} />
      <Measure icon="Cpu" tint={sc.accent} name={m.custos_semana_tokens_novos()} now={{ value: cur.fresh, text: compactNumber(cur.fresh) }} then={{ value: other.fresh, text: compactNumber(other.fresh) }} delta={change(cur, other, 'fresh', tone)} index={1} />
      <Measure icon="CircleDollarSign" tint={theme.tokens.status.success} name={m.custos_semana_estimativa()} now={{ value: cur.cost, text: money(cur.cost) }} then={{ value: other.cost, text: money(other.cost) }} delta={change(cur, other, 'cost', tone)} index={2} />
      <View accessible accessibilityLabel={`${m.custos_semana_sessoes()}, ${m.custos_semana_esta()}: ${number(cur.sessions)}, ${number(cur.subagents)}, ${m.mobile_costs_compared()}: ${number(other.sessions)}, ${number(other.subagents)}`}
        style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: SPACE[2], paddingTop: SPACE[3], borderTopWidth: 1, borderColor: sc.border }}>
        <Text style={{ color: sc.muted, fontSize: theme.base.text.xs }}>{m.custos_semana_sessoes()}</Text>
        <Text style={{ color: sc.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>
          {`${number(cur.sessions)} · ${number(cur.subagents)}`}<Text style={{ color: sc.muted, fontWeight: theme.base.weight.normal }}>{`   |   ${number(other.sessions)} · ${number(other.subagents)}`}</Text>
        </Text>
      </View>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', columnGap: SPACE[4], rowGap: SPACE[1], paddingTop: SPACE[3] }}>
        <Legend color={sc.accent} text={m.custos_semana_esta()} />
        <Legend color={sc.muted} text={m.mobile_costs_legend_then({ semana: label.toLocaleLowerCase() })} />
      </View>
    </View>
    {week.away.length > 0 && <Copy muted>{m.custos_semana_fora({ maquinas: week.away.join(', ') })}</Copy>}
  </Panel>;
}

/** Com a % das duas semanas: quanto rendeu cada 1% do limite. */
function Yield({ mine, theirs, ratio, label, sentence }: { mine: number; theirs: number; ratio: number; label: string; sentence: string }) {
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const tone = ratio < -5 ? theme.tokens.status.error : ratio > 5 ? theme.tokens.status.success : sc.muted;
  return <View style={{ gap: SPACE[2] }}>
    <View accessible style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3], padding: SPACE[3], borderRadius: RADIUS.md, backgroundColor: withAlpha(tone, 0.08) }}>
      <IconChip name={ratio < -5 ? 'TrendingDown' : ratio > 5 ? 'TrendingUp' : 'Equal'} color={tone} size={36} />
      <View style={{ flex: 1, gap: SPACE[0.5] }}>
        <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{m.custos_semana_rendeu_titulo()}</Text>
        <Text numberOfLines={1} adjustsFontSizeToFit style={{ color: sc.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{tokensText(mine)}</Text>
        <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{`${label}: ${tokensText(theirs)}`}</Text>
      </View>
      <Pill icon={ratio < 0 ? 'TrendingDown' : 'TrendingUp'} text={ratio < 0 ? m.custos_semana_rendeu_menos({ n: number(Math.abs(ratio)) }) : m.custos_semana_rendeu_mais({ n: number(Math.abs(ratio)) })} color={tone} />
    </View>
    <Text style={{ color: sc.text, fontSize: theme.base.text.sm, lineHeight: 21 }}>{sentence}</Text>
  </View>;
}

/** Sem a % da semana comparada: quanto o uso mudou, com os dois números. */
function UsageChange({ delta, cur, other, phrase }: { delta: number | null; cur: WeekPoint; other: WeekPoint; phrase: string }) {
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const same = delta !== null && Math.abs(delta) < 0.5;
  const tone = delta === null || same ? sc.muted : delta > 0 ? theme.tokens.status.error : theme.tokens.status.success;
  const headline = delta === null ? m.mobile_costs_week_none({ rotulo: phrase }) : same ? m.mobile_costs_week_same({ rotulo: phrase })
    : delta > 0 ? m.mobile_costs_week_more({ n: number(delta), rotulo: phrase }) : m.mobile_costs_week_less({ n: number(-delta), rotulo: phrase });
  return <View accessible style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3], padding: SPACE[3], borderRadius: RADIUS.md, backgroundColor: withAlpha(tone, 0.08) }}>
    <IconChip name={delta === null || same ? 'Equal' : delta > 0 ? 'TrendingUp' : 'TrendingDown'} color={tone} size={36} />
    <View style={{ flex: 1, gap: SPACE[0.5] }}>
      <Text style={{ color: sc.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{headline}</Text>
      <Text style={{ color: sc.muted, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] }}>{m.mobile_costs_week_now_then({ agora: compactNumber(cur.fresh), antes: compactNumber(other.fresh) })}</Text>
    </View>
  </View>;
}

function change(cur: WeekPoint, other: WeekPoint, key: 'fresh' | 'cost', tone: (delta: number | null) => string) {
  const delta = relativeChange(cur[key], other[key]);
  return delta === null ? null : { text: `${signedNumber(delta)}%`, color: tone(delta) };
}

type Amount = { value: number; text: string } | null;

/** Uma medida nas duas semanas: o ícone e a barra na cor do assunto, o valor desta com a variação e, embaixo, o da comparada na mesma escala. */
function Measure({ icon, tint, name, now, then, delta, index, note = null }: { icon: IconName; tint: string; name: string; now: Amount; then: Amount; delta: { text: string; color: string } | null; index: number; note?: string | null }) {
  const sc = useSettingsColors();
  const { theme } = useUnistyles();
  const top = Math.max(now?.value ?? 0, then?.value ?? 0, 1e-9);
  const missing = m.custos_semana_sem_pct();
  const bar = (item: Amount, color: string, height: number) => <View style={{ height, borderRadius: RADIUS.xs, backgroundColor: sc.hover, overflow: 'hidden' }}><GrowFill percent={(item?.value ?? 0) / top * 100} color={color} height={height} delay={index * 80} /></View>;
  return <View accessible accessibilityLabel={[name, `${m.custos_semana_esta()}: ${now?.text ?? missing}`, `${m.mobile_costs_compared()}: ${then?.text ?? missing}`, delta?.text, note].filter(Boolean).join(', ')}
    style={{ flexDirection: 'row', alignItems: 'flex-start', gap: SPACE[3], paddingVertical: SPACE[3], borderTopWidth: index ? 1 : 0, borderColor: sc.border }}>
    <IconChip name={icon} color={tint} />
    <View style={{ flex: 1, gap: SPACE[1.5] }}>
      <View style={{ minHeight: 28, flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
        <Text numberOfLines={1} style={{ flex: 1, color: sc.text, fontSize: theme.base.text.sm }}>{name}</Text>
        <Text numberOfLines={1} style={{ color: sc.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{now?.text ?? missing}</Text>
        {delta && <Pill text={delta.text} color={delta.color} />}
      </View>
      <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
        <View style={{ flex: 1, gap: SPACE[1] }}>
          {bar(now, tint, 6)}{bar(then, sc.muted, 4)}
        </View>
        <Text numberOfLines={1} style={{ color: sc.muted, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{then?.text ?? missing}</Text>
      </View>
      {note && <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
        <Icon name="RotateCcw" size={12} color={sc.text} />
        <Text style={{ flex: 1, color: sc.muted, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>
          {note.split(/([\d.,]+%)/).map((part, at) => at % 2 ? <Text key={at} style={{ color: sc.text, fontWeight: theme.base.weight.semibold }}>{part}</Text> : part)}
        </Text>
      </View>}
    </View>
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
  const given = weekReset(account);
  const reset = given && m.custos_reset_em({ quando: dayMonth(given.ts) });
  return <Pressable accessibilityRole="button" accessibilityLabel={`${weekAccountName(account)}: ${number(account.pct)}%. ${pill.text}. ${renews}${reset ? `. ${reset}` : ''}`} accessibilityState={{ expanded }}
    onPress={() => { haptic.selection(); onPress(); }}
    style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[3], paddingVertical: SPACE[1] }}>
    <Ring size={44} fraction={account.pct / 100} color={tone} value={number(account.pct)} label={m.custos_limite_usado()} />
    <View style={{ flex: 1, gap: SPACE[0.5] }}>
      <Text numberOfLines={1} style={{ color: sc.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{weekAccountName(account)}</Text>
      <Text numberOfLines={reset ? 2 : 1} style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{renews}{reset && <> · <Text style={{ color: sc.text }}>{reset}</Text></>}</Text>
    </View>
    <Pill text={pill.text} color={pill.color} />
    <Icon name={expanded ? 'ChevronDown' : 'ChevronRight'} size={16} color={sc.muted} />
  </Pressable>;
}
