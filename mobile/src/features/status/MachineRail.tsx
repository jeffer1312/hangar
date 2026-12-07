import { memo } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import Svg from 'react-native-svg';
import { useUnistyles } from 'react-native-unistyles';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { INK, RADIUS, SPACE } from '../../theme/scale';
import { RingArcs, bandParts, useBandColors } from './StatusParts';
import type { RailItem } from './machines';
import * as m from '@hangar/core/src/paraglide/messages';

const RING = 26;
const RAIL_WIDTH = 64;

/** O nome falado da máquina: fora do ar ou com os problemas sérios dela. */
export function machineLabel(it: RailItem): string {
  if (it.unreachable) return m.mobile_status_machine_unreachable({ name: it.label });
  if (it.bad === 0) return it.label;
  return `${it.label}, ${it.bad === 1 ? m.status_pop_bad_one() : m.status_pop_bad({ count: String(it.bad) })}`;
}

/** Os dois anéis do ícone em miniatura (fora memória, dentro CPU) e o número vermelho; fora do ar, apagados e vazios. */
function MiniRings({ item }: { item: RailItem }) {
  const { theme } = useUnistyles();
  const colors = useBandColors();
  return <View style={{ width: RING, height: RING, opacity: item.unreachable ? 0.45 : 1 }}>
    <Svg width={RING} height={RING}>
      <RingArcs cx={RING / 2} r={10.7} width={2.1} parts={bandParts(item.bands?.mem, colors)} />
      <RingArcs cx={RING / 2} r={7.2} width={2.1} parts={bandParts(item.bands?.cpu, colors)} />
    </Svg>
    {item.bad > 0 ? <View style={{ position: 'absolute', top: -SPACE[1], right: -SPACE[2], minWidth: 16, height: 16, paddingHorizontal: SPACE[0.5],
      borderRadius: RADIUS.full, alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.status.error }}>
      <Text style={{ color: INK.onAccent, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.bold }}>{String(item.bad)}</Text>
    </View> : null}
  </View>;
}

/** Uma máquina: no trilho, anel em cima e nome embaixo; na tela, pílula com anel e nome lado a lado. */
const MachineButton = memo(function MachineButton({ item, on, chip, onSelect }: { item: RailItem; on: boolean; chip?: boolean; onSelect: (id: string) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Pressable accessibilityRole="button" accessibilityLabel={machineLabel(item)} accessibilityState={{ selected: on }}
    onPress={() => { haptic.selection(); onSelect(item.id); }}
    style={({ pressed }) => ({ minHeight: 44, alignItems: 'center', justifyContent: 'center',
      ...(chip ? { flexDirection: 'row' as const, gap: SPACE[2], paddingHorizontal: SPACE[3], borderRadius: RADIUS.full }
        : { width: RAIL_WIDTH - SPACE[2], gap: SPACE[0.5], paddingVertical: SPACE[1.5], borderRadius: RADIUS.sm }),
      backgroundColor: on ? withAlpha(c.accent, 0.2) : pressed ? c.hover : chip ? withAlpha(c.text, 0.05) : 'transparent' })}>
    <MiniRings item={item} />
    <Text numberOfLines={1} style={{ maxWidth: chip ? 160 : RAIL_WIDTH - SPACE[3], color: on ? c.text : c.muted,
      fontSize: chip ? theme.base.text.xs : theme.base.text.xxxs, fontWeight: on ? theme.base.weight.semibold : theme.base.weight.normal }}>{item.label}</Text>
  </Pressable>;
});

/** Trilho do painel do ícone, na borda esquerda: uma máquina por linha, na ordem do bloco de máquinas. */
export const MachineRail = memo(function MachineRail({ items, selected, onSelect }: { items: RailItem[]; selected: string; onSelect: (id: string) => void }) {
  const c = useSettingsColors();
  return <ScrollView style={{ flexGrow: 0, width: RAIL_WIDTH, borderRightWidth: 1, borderRightColor: c.border, backgroundColor: withAlpha(c.text, 0.03) }}
    contentContainerStyle={{ alignItems: 'center', gap: SPACE[1], paddingVertical: SPACE[3] }}>
    {items.map((it) => <MachineButton key={it.id} item={it} on={it.id === selected} onSelect={onSelect} />)}
  </ScrollView>;
});

/** A mesma escolha no topo da tela de Status, em pílulas que rolam de lado. */
export const MachineChips = memo(function MachineChips({ items, selected, onSelect }: { items: RailItem[]; selected: string; onSelect: (id: string) => void }) {
  return <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: SPACE[2], paddingTop: SPACE[1] }}>
    {items.map((it) => <MachineButton key={it.id} chip item={it} on={it.id === selected} onSelect={onSelect} />)}
  </ScrollView>;
});
