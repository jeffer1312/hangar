import { useEffect, useState, type ReactNode } from 'react';
import { Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { Aquecendo, fetchCostsWeekForServer, intlLocale, motivoDoServidor, type CostsWeek, type CostsWeekAccount, type Server } from '@hangar/core';
import * as m from '../../paraglide/messages';
import { SPACE } from '../../theme/scale';
import { useSettingsColors } from '../config/colors';
import { useTourAnchor } from '../tour/TourAnchor';
import { Panel } from './CostsVisuals';
import { Action, Copy, compactNumber, number } from './ReportUI';

type Load = { status: 'loading' } | { status: 'warming' } | { status: 'error'; message: string } | { status: 'ok'; data: CostsWeek };

const DAY = 86400;

function span(secs: number): string {
  const hours = Math.max(0, Math.round(secs / 3600));
  return hours >= 24 ? m.custos_limite_dias_horas({ d: Math.floor(hours / 24), h: hours % 24 }) : m.custos_limite_horas({ h: Math.max(1, hours) });
}

const when = (secs: number) => new Date(secs * 1000).toLocaleString(intlLocale(), { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' });

const sourceName = (provider: string) => provider === 'claude' ? m.custos_claude_code() : provider === 'codex' ? 'Codex' : provider;

export function WeekAccount({ account, money, now }: { account: CostsWeekAccount; money: (value: number) => string; now: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { pct, uso: u } = account;
  const source = sourceName(account.provedor);
  const name = !account.label ? source : account.label.startsWith(source) ? account.label : `${source} · ${account.label}`;
  const tone = pct >= 80 ? theme.tokens.status.error : pct >= 50 ? theme.tokens.status.warning : theme.tokens.status.success;
  const rows = [
    { label: m.custos_limite_entrada(), color: c.accent, tokens: u.input + u.cache_write, cost: u.cost_input + u.cost_cache_write },
    { label: m.custos_limite_saida(), color: theme.tokens.status.warning, tokens: u.output, cost: u.cost_output },
    { label: m.custos_limite_cache_lido(), color: theme.tokens.status.success, tokens: u.cache_read, cost: u.cost_cache_read },
  ];
  const total = rows.reduce((sum, row) => sum + row.cost, 0);
  const elapsed = (now - account.inicio_ts) / DAY;
  const left = Math.max(0, (account.reset_ts - now) / DAY);
  const perDay = elapsed >= 0.25 ? pct / elapsed : null;
  const cell = (tokens: number | null, cost: number) => <View style={{ flex: 1, alignItems: 'flex-end' }}>
    {tokens !== null && <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] }}>{compactNumber(tokens)}</Text>}
    <Text style={{ color: tokens === null ? c.text : c.muted, fontSize: theme.base.text.xs, fontWeight: tokens === null ? theme.base.weight.semibold : undefined, fontVariant: ['tabular-nums'] }}>{money(cost)}</Text>
  </View>;
  const line = (key: string, label: ReactNode, tokens: number | null, cost: number) => <View key={key} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingVertical: SPACE[1.5], borderTopWidth: 1, borderColor: c.border }}>
    <View style={{ width: 76 }}>{label}</View>{cell(tokens, cost)}{cell(tokens === null ? null : tokens / pct, cost / pct)}{cell(tokens === null ? null : tokens * 100 / pct, cost * 100 / pct)}
  </View>;
  return <View style={{ gap: SPACE[2], paddingTop: SPACE[3], borderTopWidth: 1, borderColor: c.border }}>
    <View style={{ flexDirection: 'row', alignItems: 'flex-start', gap: SPACE[2] }}>
      <View style={{ flex: 1, gap: SPACE[0.5] }}>
        <Text style={{ color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{name}</Text>
        <Copy muted>{m.custos_limite_janela({ inicio: when(account.inicio_ts), fim: when(account.reset_ts), resta: span(account.reset_ts - now) })}</Copy>
      </View>
      <Text style={{ color: c.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{`${number(pct)}%`}</Text>
    </View>
    <View style={{ height: 8, borderRadius: theme.base.radius.xs, backgroundColor: c.borderStrong, overflow: 'hidden' }}>
      <View style={{ height: 8, width: `${Math.min(100, Math.max(1, pct))}%`, backgroundColor: tone }} />
    </View>
    {pct < 5 ? <Copy muted>{m.custos_limite_pouco()}</Copy> : u.input + u.output + u.cache_write + u.cache_read === 0 ? <Copy muted>{m.custos_limite_sem_uso()}</Copy> : <>
      <View style={{ flexDirection: 'row', gap: SPACE[2] }}>
        <View style={{ width: 76 }} />
        {[m.custos_limite_col_usado(), m.custos_limite_col_1(), m.custos_limite_col_100()].map((title) => <Text key={title} style={{ flex: 1, textAlign: 'right', color: c.muted, fontSize: theme.base.text.xs }}>{title}</Text>)}
      </View>
      {rows.map((row) => line(row.label, <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
        <View style={{ width: 9, height: 9, borderRadius: theme.base.radius.xs, backgroundColor: row.color }} /><Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{row.label}</Text>
      </View>, row.tokens, row.cost))}
      {line('total', <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{m.custos_limite_total()}</Text>, null, total)}
      {(u.unpriced ?? 0) > 0 && <Copy muted>{m.custos_limite_sem_preco()}</Copy>}
      {perDay !== null && <Copy>{pct + perDay * left >= 100
        ? m.custos_limite_ritmo_estoura({ pct: number(perDay), tempo: span((100 - pct) / perDay * DAY) })
        : m.custos_limite_ritmo_fim({ pct: number(perDay), final: number(pct + perDay * left) })}</Copy>}
    </>}
  </View>;
}

const machineState = (estado: string) => ({ fora: m.custos_limite_estado_fora(), sem_versao: m.custos_limite_estado_sem_versao(),
  aquecendo: m.custos_limite_estado_aquecendo() } as Record<string, string | undefined>)[estado] ?? m.custos_limite_estado_falhou();

/** O limite semanal vem da máquina ativa, que soma as outras do peers.json dela. */
export function WeekLimit({ server, money, focused }: { server: Server | undefined; money: (value: number) => string; focused: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [load, setLoad] = useState<Load>({ status: 'loading' });
  const [attempt, setAttempt] = useState(0);
  const anchor = useTourAnchor(server ? 'costs-week-limit' : null);
  useEffect(() => {
    if (!server || !focused) return;
    let alive = true;
    setLoad({ status: 'loading' });
    fetchCostsWeekForServer(server).then(
      (data) => { if (alive) setLoad({ status: 'ok', data }); },
      (error: unknown) => { if (alive) setLoad(error instanceof Aquecendo ? { status: 'warming' } : { status: 'error', message: motivoDoServidor(error) ?? m.native_network_error() }); },
    );
    return () => { alive = false; };
  }, [server, focused, attempt]);
  if (!server) return null;
  const now = Date.now() / 1000;
  const summed = load.status === 'ok' ? load.data.maquinas.filter((item) => item.estado === 'ok').map((item) => item.local ? m.custos_limite_esta() : item.id) : [];
  const left = load.status === 'ok' ? load.data.maquinas.filter((item) => item.estado !== 'ok').map((item) => `${item.id} (${machineState(item.estado)})`) : [];
  return <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false}><Panel title={m.custos_limite_titulo()} icon="Gauge">
    <Copy muted>{m.custos_limite_pe()}</Copy>
    {load.status === 'loading' && <Copy muted>{m.custos_limite_carregando()}</Copy>}
    {load.status === 'warming' && <><Copy muted>{m.custos_limite_aquecendo()}</Copy><Action label={m.config_server_tentar_de_novo()} onPress={() => setAttempt((n) => n + 1)} /></>}
    {load.status === 'error' && <><Text style={{ color: theme.tokens.status.warning, fontSize: theme.base.text.sm }}>{load.message}</Text><Action label={m.config_server_tentar_de_novo()} onPress={() => setAttempt((n) => n + 1)} /></>}
    {load.status === 'ok' && !load.data.contas.length && <Copy muted>{m.custos_limite_vazio()}</Copy>}
    {load.status === 'ok' && load.data.contas.map((account) => <WeekAccount key={account.id} account={account} money={money} now={now} />)}
    {summed.length > 0 && <Copy muted>{m.custos_limite_somado({ maquinas: summed.join(', ') })}</Copy>}
    {left.length > 0 && <Copy muted>{m.custos_limite_fora({ maquinas: left.join(', ') })}</Copy>}
    {load.status === 'ok' && load.data.contas.length > 0 && <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{m.custos_limite_nota()}</Text>}
  </Panel></View>;
}
