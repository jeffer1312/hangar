import { useEffect, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import Svg, { Polyline } from 'react-native-svg';
import { usePathname, useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { healthOf, type StatusAttentionTarget } from '@hangar/core';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { ActionButton, StatusRefresh } from './StatusParts';
import { duration } from './format';
import { Header, Summary } from './HealthSummary';
import type { StatusView } from './useStatus';
import type { RailItem } from './machines';
import { MachineRail, MachinePicker } from './MachineRail';
import * as m from '@hangar/core/src/paraglide/messages';

const STATUS = '/config/status';

/** A linha do monitor cardíaco do mock, parada: o servidor não dá sinal. */
function Flatline({ color }: { color: string }) {
  return <View style={{ height: 46, borderRadius: RADIUS.md, overflow: 'hidden', backgroundColor: withAlpha(color, 0.08) }}>
    <Svg width="100%" height={46} viewBox="0 0 300 46" preserveAspectRatio="none">
      <Polyline points="0,30 110,30 118,30 124,16 130,30 300,30" fill="none" stroke={color} strokeWidth={2} strokeLinejoin="round" />
    </Svg>
  </View>;
}

/**
 * Painel do ícone: o resumo do Status num toque, preso ao ícone. O celular não reinicia servidor.
 * `onNavigate` roda ao sair do painel para outra tela (a gaveta que o contém se fecha).
 */
export function HealthPanel({ open, anchor, view, serverId, items, onRetry, onReload, onClose, onNavigate }: {
  open: boolean; anchor: View | null; view: StatusView; serverId?: string; items?: RailItem[] | null; onRetry: () => void;
  onReload?: (id: string) => void; onClose: () => void; onNavigate?: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const pathname = usePathname();
  const [picked, setPicked] = useState<string | null>(null);
  const [choosing, setChoosing] = useState(false);
  // Fechou: a próxima abertura volta a esta máquina.
  useEffect(() => { if (!open) { setPicked(null); setChoosing(false); } }, [open]);
  const remote = items?.find((it) => it.id === picked && !it.local);
  const leave = () => { onClose(); onNavigate?.(); };
  const go = (path: string) => { leave(); router.push(path as never); };
  // Com a tela de Status já aberta, o pedido vai a ela em vez de empilhar outra; `machine` é a máquina que ela mostra.
  const openStatus = (target?: StatusAttentionTarget | 'alerts') => {
    const machine = remote?.id;
    if (pathname !== STATUS) {
      const query = [machine ? `machine=${encodeURIComponent(machine)}` : '', target ? `jump=${target}` : ''].filter(Boolean).join('&');
      go(query ? `${STATUS}?${query}` : STATUS);
      return;
    }
    leave();
    router.setParams({ machine, jump: target ?? 'overview' });
  };
  const error = theme.tokens.status.error;
  const loading = (sub: string) => <Header color={c.faint} mark="…" title={m.status_loading()} sub={sub} />;
  // Leitura que falhou sozinha não é ação da pessoa: sem o amarelo de aviso, só o texto e o "Tentar de novo".
  const failed = (sub: string) => <Header color={c.faint} mark="…" title={m.status_error_title()} sub={sub} />;
  const local = items?.find((it) => it.local);
  const id = remote?.id ?? local?.id ?? '';
  const label = remote?.label ?? local?.label ?? (view.kind === 'none' ? '' : view.label);
  const snap = remote ? remote.snap : view.kind === 'ok' ? view.snap : undefined;
  const busy = remote ? remote.refreshing : view.kind === 'ok' && view.refreshing;
  const updatingList = remote?.unreachable && view.kind === 'ok' && view.manualRefresh;
  const refreshFailed = remote ? remote.refreshFailed : view.kind === 'ok' && view.refreshFailed;
  const health = snap && healthOf(snap);
  const warnings = health?.warn === 1 ? m.status_pop_soft_one() : m.status_pop_soft({ count: String(health?.warn ?? 0) });
  const refresh = () => remote && !remote.unreachable && onReload ? onReload(remote.id) : onRetry();
  const body = snap ? <Summary snap={snap} serverId={remote ? undefined : serverId} pills={!items} go={go} openStatus={openStatus} />
    : remote ? remote.unreachable ? failed(m.mobile_status_machine_unreachable({ name: label })) : remote.failed ? failed(label) : loading(label)
        : view.kind === 'down' ? <>
          <Header color={error} mark="!" title={m.status_down_title({ server: view.label })}
            sub={view.since !== undefined ? m.status_pop_down_for({ time: duration(Date.now() - view.since) }) : undefined} />
          <Flatline color={error} />
          <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], padding: SPACE[2], borderRadius: RADIUS.sm,
            borderWidth: 1, borderColor: withAlpha(error, 0.35), backgroundColor: withAlpha(error, 0.14) }}>
            <View style={{ width: 24, height: 24, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(error, 0.3) }}>
              <Text style={{ color: error, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold }}>!</Text>
            </View>
            <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.xs }}>{m.status_down_body()}</Text>
          </View>
        </>
        : view.kind === 'error' ? failed(view.label)
        : view.kind === 'loading' ? loading(view.label) : null;
  const retry = remote ? remote.failed || remote.unreachable : view.kind === 'down' || view.kind === 'error';
  const select = (next: string) => { setPicked(next); setChoosing(false); };
  return <AnchoredPanel open={open} anchor={anchor} placement="below" onClose={onClose} label={m.status_icon_label()} closeLabel={m.status_pop_close()}
    radius={RADIUS.lg} padding={0} maxHeightRatio={0.8}>
    {choosing && items ? <MachinePicker items={items} selected={id} onSelect={select} onBack={() => setChoosing(false)} />
      : <View style={{ flexDirection: 'row', flexShrink: 1, borderRadius: RADIUS.lg, overflow: 'hidden' }}>
        {items ? <MachineRail items={items} selected={id} onSelect={setPicked} /> : null}
        <View style={{ flex: 1, minWidth: 0 }}>
          <View style={{ flexDirection: 'row', alignItems: 'center', paddingHorizontal: SPACE[3], gap: SPACE[2], borderBottomWidth: 1, borderBottomColor: c.border }}>
            <Pressable accessibilityRole={items ? 'button' : undefined} accessibilityLabel={items ? m.status_machines_title() : label}
              accessibilityValue={{ text: label }} disabled={!items} onPress={() => { haptic.selection(); setChoosing(true); }}
              style={{ flex: 1, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
              <Icon name="Monitor" size={16} color={c.muted} />
              <Text style={{ flexShrink: 1, color: c.text, ...theme.type.control }}>{label}</Text>
              {items ? <Icon name="ChevronDown" size={14} color={c.muted} /> : null}
            </Pressable>
            {snap && open ? <StatusRefresh generatedAt={snap.generated_at} busy={busy} onPress={refresh} /> : null}
          </View>
          <ScrollView key={id} style={{ flexGrow: 0 }} contentContainerStyle={{ gap: SPACE[3], padding: SPACE[3] }}>
            {refreshFailed ? <Text accessibilityRole="alert" style={{ ...theme.type.meta, color: c.muted }}>{m.status_error_title()}</Text> : null}
            {body}
            <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'space-between', gap: SPACE[1],
              paddingTop: SPACE[2], borderTopWidth: 1, borderTopColor: c.border }}>
              {health?.warn ? <Pressable accessibilityRole="button" accessibilityLabel={warnings}
                onPress={() => { haptic.selection(); openStatus('alerts'); }} style={{ flexDirection: 'row', minHeight: 44, alignItems: 'center', gap: SPACE[1] }}>
                <Icon name="TriangleAlert" size={15} color={theme.tokens.status.warning} />
                <Text style={{ color: theme.tokens.status.warning, fontSize: theme.base.text.xxs }}>{warnings}</Text>
                <Icon name="ChevronRight" size={12} color={theme.tokens.status.warning} />
              </Pressable> : health && !health.bad ? <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_no_warnings()}</Text> : null}
              {updatingList ? <Text accessibilityLiveRegion="polite" style={{ color: c.muted, ...theme.type.meta }}>{m.status_loading()}</Text>
                : busy && !snap ? null : retry ? <ActionButton icon="RefreshCw" label={remote?.unreachable ? m.status_check_availability() : m.status_retry()} onPress={refresh} />
                : <ActionButton primary icon="Activity" label={m.status_pop_open()} onPress={() => openStatus()} />}
            </View>
          </ScrollView>
        </View>
      </View>}
  </AnchoredPanel>;
}
