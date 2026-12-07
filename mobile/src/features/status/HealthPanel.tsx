import { useEffect, useState } from 'react';
import { ScrollView, Text, View } from 'react-native';
import Svg, { Polyline } from 'react-native-svg';
import { usePathname, useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import type { StatusAttentionTarget } from '@hangar/core';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { ActionButton } from './StatusParts';
import { duration } from './format';
import { Header, Summary } from './HealthSummary';
import type { StatusView } from './useStatus';
import type { RailItem } from './machines';
import { MachineRail } from './MachineRail';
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
  // Fechou: a próxima abertura volta a esta máquina.
  useEffect(() => { if (!open) setPicked(null); }, [open]);
  const remote = items?.find((it) => it.id === picked && !it.local);
  const leave = () => { onClose(); onNavigate?.(); };
  const go = (path: string) => { leave(); router.push(path as never); };
  // Com a tela de Status já aberta, o pedido vai a ela em vez de empilhar outra; `machine` é a máquina que ela mostra.
  const openStatus = (target?: StatusAttentionTarget) => {
    const machine = remote?.id;
    if (pathname !== STATUS) {
      const query = [machine ? `machine=${encodeURIComponent(machine)}` : '', target ? `jump=${target}` : ''].filter(Boolean).join('&');
      go(query ? `${STATUS}?${query}` : STATUS);
      return;
    }
    leave();
    router.setParams(target ? { machine, jump: target } : { machine });
  };
  const error = theme.tokens.status.error;
  const loading = (sub: string) => <Header score={{ value: 0, color: c.faint, mark: '…' }} title={m.status_loading()} sub={sub} />;
  // Leitura que falhou sozinha não é ação da pessoa: sem o amarelo de aviso, só o texto e o "Tentar de novo".
  const failed = (sub: string) => <Header score={{ value: 0, color: c.faint, mark: '…' }} title={m.status_error_title()} sub={sub} />;
  const body = remote ? <>
    {remote.snap ? <Summary snap={remote.snap} pills={false} go={go} openStatus={openStatus} />
      : remote.unreachable || remote.failed ? failed(remote.label) : loading(remote.label)}
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'flex-end', gap: SPACE[2] }}>
      {remote.failed ? onReload ? <ActionButton icon="RefreshCw" label={m.status_retry()} onPress={() => onReload(remote.id)} /> : null
        : !remote.unreachable ? <ActionButton primary icon="Activity" label={m.mobile_status_open_on({ name: remote.label })} onPress={() => openStatus()} /> : null}
    </View>
  </> : <>
      {view.kind === 'ok' ? <Summary snap={view.snap} serverId={serverId} pills={!items} go={go} openStatus={openStatus} />
        : view.kind === 'down' ? <>
          <Header score={{ value: 1, color: error, mark: '!' }} title={m.status_down_title({ server: view.label })}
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
        : view.kind === 'loading' ? loading(view.label) : null}
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'flex-end', gap: SPACE[2] }}>
        {view.kind === 'down' || view.kind === 'error'
          ? <ActionButton icon="RefreshCw" label={m.status_retry()} onPress={onRetry} />
          : <ActionButton primary icon="Activity" label={m.status_pop_open()} onPress={() => openStatus()} />}
      </View>
  </>;
  const scroll = <ScrollView style={items ? { flex: 1 } : undefined} contentContainerStyle={{ gap: SPACE[3], padding: items ? SPACE[4] : 0 }}>{body}</ScrollView>;
  return <AnchoredPanel open={open} anchor={anchor} placement="below" onClose={onClose} label={m.status_icon_label()} closeLabel={m.status_pop_close()}
    radius={RADIUS.md} padding={items ? 0 : SPACE[4]} maxHeightRatio={0.8}>
    {items ? <View style={{ flexDirection: 'row', flexShrink: 1, borderRadius: RADIUS.md, overflow: 'hidden' }}>
      <MachineRail items={items} selected={remote?.id ?? items.find((it) => it.local)?.id ?? ''} onSelect={setPicked} />
      {scroll}
    </View> : scroll}
  </AnchoredPanel>;
}
