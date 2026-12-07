import { Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  countedItems, moveItem, rowLooks, slotCapacity, slotItems,
  type RowEdit, type RowLook, type RowSlot, type RowView, type RowViewLayout,
} from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from '../config/colors';
import { isTabletLandscape } from '../tablet/layout';
import { lookName, pieceName, slotName } from './texts';
import * as m from '@hangar/core/src/paraglide/messages';

type Props = {
  view: RowView;
  layout: RowViewLayout;
  /** A peça aberta; `null` fecha a folha. */
  at: [RowSlot, number] | null;
  onClose: () => void;
  onMove: (to: [RowSlot, number]) => void;
  onLook: (look: RowLook) => void;
  onRemoveSpacer: () => void;
};

/**
 * O que se faz com uma peça sem arrastar: escolher o jeito, mudar de linha, de ordem ou ocultar. É o caminho de quem
 * não consegue arrastar e o do leitor de tela.
 */
export function PieceSheet({ view, layout, at, onClose, onMove, onLook, onRemoveSpacer }: Props) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { width, height } = useWindowDimensions();
  // No tablet a prévia fica mais abaixo no editor: a folha da peça é menor para não cobri-la.
  const tablet = isTabletLandscape({ width, height });
  const item = at ? slotItems(layout, at[0])[at[1]] : undefined;
  const open = !!at && !!item;
  const looks = item ? rowLooks(item.piece) : [];
  const targets = layout.slots.map(([slot]) => slot).filter((s) => s !== 'hidden');
  const items = at ? slotItems(layout, at[0]) : [];
  const option = (key: string, label: string, opts: { onPress?: () => void; right?: string; checked?: boolean; radio?: boolean; danger?: boolean; disabled?: boolean }) => (
    <Pressable key={key} onPress={opts.onPress} disabled={opts.disabled || !opts.onPress}
      accessibilityRole={opts.radio ? 'radio' : 'button'} accessibilityLabel={opts.right ? `${label}, ${opts.right}` : label}
      accessibilityState={{ checked: opts.radio ? !!opts.checked : undefined, selected: !opts.radio && opts.checked ? true : undefined, disabled: !!opts.disabled }}
      style={({ pressed }) => [styles.option, { borderBottomColor: c.border }, pressed && { backgroundColor: c.hover }]}>
      <Text style={[styles.optionText, { color: opts.danger ? theme.tokens.status.error : opts.checked && !opts.radio ? c.accentText : opts.disabled ? c.faint : c.text }]}>{label}</Text>
      {opts.radio ? <View style={[styles.radio, { borderColor: opts.checked ? c.accent : c.borderStrong }]}>
        {opts.checked ? <View style={[styles.radioDot, { backgroundColor: c.accent }]} /> : null}
      </View>
        : opts.checked ? <Icon name="Check" size={16} color={c.accentText} />
          : opts.right ? <Text style={[styles.right, { color: c.faint }]}>{opts.right}</Text>
            : opts.onPress && !opts.danger ? <Icon name="ChevronRight" size={16} color={c.faint} /> : null}
    </Pressable>
  );
  const dry = (to: RowSlot): RowEdit | null => (at ? moveItem(layout, at, [to, slotItems(layout, to).length]) : null);
  // Meia tela no celular e um terço no tablet: a prévia no alto do editor continua à vista enquanto a peça muda.
  return (
    <Sheet open={open} onDismiss={onClose} sizes={[tablet ? 'small' : 'medium']} scrollable>
      {open && at && item ? <ScrollView contentContainerStyle={styles.body}>
        <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{pieceName(item.piece)}</Text>
        {looks.length > 1 ? <>
          <Text accessibilityRole="header" style={[styles.caption, { color: c.faint }]}>{m.mobile_row_layout_look()}</Text>
          <View accessibilityRole="radiogroup" accessibilityLabel={m.mobile_row_layout_look()}>
            {looks.map((look) => option(look, lookName(look), { radio: true, checked: item.look === look, onPress: item.look === look ? undefined : () => onLook(look) }))}
          </View>
        </> : null}
        <Text accessibilityRole="header" style={[styles.caption, { color: c.faint }]}>{m.mobile_row_layout_move_to()}</Text>
        {targets.flatMap((slot) => {
          if (slot === at[0]) return [option(slot, `${slotName(slot)} · ${m.mobile_row_layout_here()}`, { checked: true, disabled: true })];
          const result = dry(slot);
          if (!result) return [];
          if (!result.ok) {
            // Linha cheia fica à vista e apagada; o que a peça nunca pode (nome em Ocultos, peça na plaquinha) nem aparece.
            return result.refusal.kind === 'line_full' ? [option(slot, slotName(slot), { right: m.mobile_row_layout_full(), disabled: true })] : [];
          }
          const counted = countedItems(slotItems(layout, slot));
          return [option(slot, slotName(slot), { right: `${counted}/${slotCapacity(slot)}`, onPress: () => onMove([slot, slotItems(layout, slot).length]) })];
        })}
        {at[0] !== 'hidden' ? <View style={[styles.option, { borderBottomColor: c.border }]}>
          <Text style={[styles.optionText, { color: c.text }]}>{m.mobile_row_layout_order()}</Text>
          <View style={styles.arrows}>
            <Pressable onPress={() => onMove([at[0], at[1] - 1])} disabled={at[1] === 0} hitSlop={8} style={styles.arrow}
              accessibilityRole="button" accessibilityLabel={m.mobile_row_layout_earlier()} accessibilityState={{ disabled: at[1] === 0 }}>
              <Icon name="ArrowLeft" size={18} color={at[1] === 0 ? c.faint : c.text} />
            </Pressable>
            <Pressable onPress={() => onMove([at[0], at[1] + 2])} disabled={at[1] >= items.length - 1} hitSlop={8} style={styles.arrow}
              accessibilityRole="button" accessibilityLabel={m.mobile_row_layout_later()} accessibilityState={{ disabled: at[1] >= items.length - 1 }}>
              <Icon name="ArrowRight" size={18} color={at[1] >= items.length - 1 ? c.faint : c.text} />
            </Pressable>
          </View>
        </View> : null}
        {item.piece === 'spacer'
          ? option('remove', m.native_row_layout_remove_spacer(), { danger: true, onPress: onRemoveSpacer })
          : at[0] !== 'hidden' && item.piece !== 'name'
            ? option('hide', m.mobile_row_layout_hide(), { danger: true, onPress: () => onMove(['hidden', slotItems(layout, 'hidden').length]) })
            : null}
        {item.piece === 'name' ? <Text style={[styles.note, { color: c.faint }]}>
          {view === 'tabs' ? m.native_row_layout_refused_tab() : m.native_row_layout_refused_name()}
        </Text> : null}
      </ScrollView> : null}
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[6], gap: theme.base.space[1] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, textAlign: 'center', marginBottom: theme.base.space[2] },
  caption: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, textTransform: 'uppercase', marginTop: theme.base.space[3] },
  option: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderBottomWidth: StyleSheet.hairlineWidth, paddingVertical: theme.base.space[2] },
  optionText: { flex: 1, fontSize: theme.base.text.base },
  right: { fontSize: theme.base.text.sm },
  radio: { width: 20, height: 20, borderRadius: theme.base.radius.full, borderWidth: 2, alignItems: 'center', justifyContent: 'center' },
  radioDot: { width: 10, height: 10, borderRadius: theme.base.radius.full },
  arrows: { flexDirection: 'row', gap: theme.base.space[2] },
  arrow: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  note: { fontSize: theme.base.text.sm, marginTop: theme.base.space[3] },
}));
