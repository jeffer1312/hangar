import { memo, useCallback, useEffect, useRef } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { num, pct } from './format';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { HealthGlyph, type GlyphDims } from './StatusParts';
import type { RailItem } from './machines';
import * as m from '@hangar/core/src/paraglide/messages';

const RING = 31;
const RAIL_WIDTH = 64;
const DIMS: GlyphDims = { size: RING, glow: 0, blur: 0, outer: 12.8, inner: 8.4, stroke: 3, mark: 0,
  badge: { top: -SPACE[1], right: -SPACE[2], side: 16, text: 'xxxs' } };

/** O nome falado da máquina: fora do ar ou com os problemas sérios dela. */
export function machineLabel(it: RailItem): string {
  if (it.unreachable) return m.mobile_status_machine_unreachable({ name: it.label });
  if (it.failed) return `${it.label}, ${m.status_error_title()}`;
  if (it.bad === 0) return it.label;
  return `${it.label}, ${it.bad === 1 ? m.status_pop_bad_one() : m.status_pop_bad({ count: String(it.bad) })}`;
}

/** Os dois anéis do ícone em miniatura (fora memória, dentro CPU) e o número vermelho; fora do ar, apagados e vazios. */
function MiniRings({ item }: { item: RailItem }) {
  const c = useSettingsColors();
  return <View style={{ width: RING, height: RING, opacity: item.unreachable ? 0.45 : 1 }}>
    <HealthGlyph dims={DIMS} glow={null} bands={item.bands} badge={item.bad > 0 ? String(item.bad) : null} mark={false} />
    {item.failed || item.unreachable ? <View style={{ position: 'absolute', bottom: 0, right: -3 }}>
      <Icon name={item.unreachable ? 'X' : 'TriangleAlert'} size={12} color={c.text} />
    </View> : null}
  </View>;
}

type MachineProps = { items: RailItem[]; selected: string; onSelect: (id: string) => void };

const MachineButton = memo(function MachineButton({ item, on, onSelect, full }: {
  item: RailItem; on: boolean; onSelect: MachineProps['onSelect']; full?: boolean;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { host, sessions } = item.snap ?? {};
  const detail = item.snap ? [
    sessions && m.status_pop_sessions({ count: String(sessions.open) }),
    host && host.mem_total > 0 && `${num(100 - host.mem_available / host.mem_total * 100)}% ${m.status_pc_memory()}`,
    host && `${pct(host.cpu_pct)} ${m.status_server_cpu()}`,
  ].filter(Boolean).join(' · ') : item.failed || item.unreachable ? machineLabel(item) : m.status_loading();
  return <Pressable accessibilityRole="button" accessibilityLabel={machineLabel(item)} accessibilityValue={{ text: detail }}
    accessibilityState={{ selected: on }} onPress={() => { haptic.selection(); onSelect(item.id); }}
    style={({ pressed }) => ({ minHeight: 64, alignItems: 'center', justifyContent: 'center',
      ...(full ? { flexDirection: 'row' as const, gap: SPACE[3], paddingHorizontal: SPACE[3] }
        : { width: RAIL_WIDTH - SPACE[2], gap: SPACE[1], paddingVertical: SPACE[1] }),
      borderRadius: RADIUS.md, backgroundColor: on ? c.accentDim : pressed ? c.hover : 'transparent' })}>
    <MiniRings item={item} />
    {full ? <View style={{ flex: 1 }}>
      <Text style={{ color: c.text, ...theme.type.control }}>{item.label === item.id ? item.id : `${item.label} · ${item.id}`}</Text>
      <Text style={{ color: c.muted, ...theme.type.caption }}>{detail}</Text>
    </View> : <Text numberOfLines={1} style={{ maxWidth: RAIL_WIDTH - SPACE[2], color: on ? c.text : c.muted, fontSize: theme.base.text.xxxs,
      fontWeight: on ? theme.base.weight.semibold : theme.base.weight.normal }}>{item.label}</Text>}
    {full ? <Icon name={on ? 'Check' : 'ChevronRight'} size={16} color={on ? c.accentText : c.muted} /> : null}
  </Pressable>;
});

/** Só reposiciona ao escolher ou medir a máquina, nunca na releitura dos anéis. */
export const MachineRail = memo(function MachineRail({ items, selected, onSelect }: MachineProps) {
  const c = useSettingsColors();
  const scroll = useRef<ScrollView>(null);
  const viewport = useRef({ height: 0, top: 0 });
  const rows = useRef(new Map<string, { y: number; height: number }>());
  const reveal = useCallback(() => {
    const row = rows.current.get(selected);
    const { height, top } = viewport.current;
    if (!row || !height) return;
    const y = Math.max(row.y + row.height - height, Math.min(top, row.y));
    if (top !== y) scroll.current?.scrollTo({ y, animated: false });
  }, [selected]);
  useEffect(reveal, [reveal]);
  return <ScrollView ref={scroll} style={{ flexGrow: 0, flexShrink: 0, width: RAIL_WIDTH, borderRightWidth: 1, borderRightColor: c.border, backgroundColor: withAlpha(c.text, 0.03) }}
    onScroll={(e) => { viewport.current.top = e.nativeEvent.contentOffset.y; }} scrollEventThrottle={50}
    onLayout={(e) => { viewport.current.height = e.nativeEvent.layout.height; reveal(); }}
    contentContainerStyle={{ alignItems: 'center', gap: SPACE[1], paddingVertical: SPACE[2] }}>
    {items.map((it) => <View key={it.id} onLayout={(e) => { rows.current.set(it.id, e.nativeEvent.layout); if (it.id === selected) reveal(); }}>
      <MachineButton item={it} on={it.id === selected} onSelect={onSelect} />
    </View>)}
  </ScrollView>;
});

export function MachinePicker({ items, selected, onSelect, onBack }: MachineProps & { onBack: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <ScrollView contentContainerStyle={{ padding: SPACE[3] }}>
    <Pressable accessibilityRole="button" accessibilityLabel={m.native_settings_back()} onPress={onBack}
      style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
      <Icon name="ChevronLeft" size={18} color={c.accentText} />
      <Text style={{ color: c.accentText, ...theme.type.control }}>{m.native_settings_back()}</Text>
      <Text style={{ color: c.text, ...theme.type.control }}>{m.status_machines_title()}</Text>
    </Pressable>
    {items.map((it) => <MachineButton full key={it.id} item={it} on={it.id === selected} onSelect={onSelect} />)}
    <Text style={{ color: c.muted, ...theme.type.caption }}>{m.status_pc_rings()}</Text>
  </ScrollView>;
}
