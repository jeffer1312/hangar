import { memo, type ReactNode } from 'react';
import { Pressable, Text, TextInput, View, type TextInputProps } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { routeKind, type RouteKind, type Server } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors, withAlpha } from '../config/colors';
import * as m from '@hangar/core/src/paraglide/messages';

export type MachineView = 'edit' | 'name' | 'connection' | 'discover' | 'remote' | 'advanced' | 'identity' | 'terminal' | 'diagnostics' | 'peers' | 'maintenance' | 'tag' | 'devices';

export const MachineGroup = ({ children }: { children: ReactNode }) => <SectionCard>{children}</SectionCard>;

export function MachineRow({ title, accessibilityLabel, value, description, onPress, disabled, danger, action, selected, expanded, valueTone, checked, leading,
  meta, metaLabel, badge, trailing, tint = false }: {
  title: string;
  /** Linha desenhada sob o título (legenda com ícones); `metaLabel` é o mesmo texto para o leitor de tela. */
  meta?: ReactNode;
  metaLabel?: string;
  /** Peça à direita, no lugar do valor (pílula de estado); o texto dela vai em `metaLabel`. */
  trailing?: ReactNode;
  /** Linha que pede a atenção da pessoa. */
  tint?: boolean;
  /** Marca de aviso ao lado do título (aparelhos de teste). */
  badge?: string;
  /** Ícone à esquerda do texto (logo de serviço, avatar). */
  leading?: ReactNode;
  /** Quando o título sozinho não diz de quem é a ação (vários "Atualizar" na mesma tela). */
  accessibilityLabel?: string;
  value?: string;
  description?: string;
  onPress?: () => void;
  disabled?: boolean;
  danger?: boolean;
  action?: boolean;
  selected?: boolean;
  expanded?: boolean;
  valueTone?: 'success' | 'error' | 'accent';
  /** Linha que liga e desliga pelo toque: anuncia como interruptor e não leva seta; `mixed` enquanto o valor não é conhecido. */
  checked?: boolean | 'mixed';
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const content = <>
    {leading}
    <View style={rowStyles.texts}>
      {badge ? <View style={rowStyles.titleRow}>
        <Text style={[rowStyles.label, { color: c.text }]}>{title}</Text>
        <Text style={[rowStyles.badge, { color: theme.tokens.status.warning, backgroundColor: withAlpha(theme.tokens.status.warning, 0.15) }]}>{badge}</Text>
      </View> : <Text style={[rowStyles.label, { color: danger ? theme.tokens.status.error : action ? c.accent : c.text }]}>{title}</Text>}
      {meta}
      {description ? <Text selectable={!onPress} style={[rowStyles.description, { color: c.muted }]}>{description}</Text> : null}
    </View>
    {value ? <Text style={[rowStyles.value, { color: valueTone === 'accent' ? c.accent : valueTone ? theme.tokens.status[valueTone] : c.muted }]}>{value}</Text> : null}
    {trailing}
    {selected ? <Icon name="Check" size={18} color={c.accent} />
      // Valor em destaque já é a ação ("Adicionar"): a seta repetiria o convite.
      : onPress && !action && checked === undefined && valueTone !== 'accent' ? <Icon name="ChevronRight" size={17} color={c.faint} /> : null}
  </>;
  const style = [rowStyles.row, { borderTopColor: c.border, opacity: disabled ? 0.5 : 1 }, tint && { backgroundColor: c.accentDim }];
  return onPress ? <Pressable accessibilityRole={checked === undefined ? 'button' : 'switch'} accessibilityLabel={accessibilityLabel ?? title}
    // No interruptor o estado já é lido pelo `checked`; o texto só vale enquanto ele é `mixed`.
    // A legenda (no ar, cidade) vai no valor, que o leitor sempre lê; a dica ele pode omitir.
    accessibilityValue={announced(value && (checked === undefined || checked === 'mixed') ? value : undefined, metaLabel)}
    accessibilityHint={description || undefined}
    // No interruptor o ✓ de `selected` é só desenho: anunciar os dois soaria "selecionado, ligado".
    accessibilityState={{ disabled, selected: checked === undefined ? selected : undefined, expanded, checked }} disabled={disabled} onPress={onPress}
    style={({ pressed }) => [...style, pressed && { backgroundColor: c.hover }]}>{content}</Pressable>
    : <View style={style}>{content}</View>;
}

const ROUTE_LABELS: Record<RouteKind, () => string> = {
  local: m.mobile_machines_route_local,
  tailscale: m.mobile_machines_route_tailscale,
  saved: m.mobile_machines_route_saved,
  connect: m.mobile_machines_route_connect,
};

export const routeLabel = (server: Server) => ROUTE_LABELS[routeKind(server)]();

// Só props primitivas e `onOpen` estável: a lista redesenha a cada evento de qualquer servidor.
export const MachineListRow = memo(function MachineListRow({ id, onOpen, ...row }: {
  id: string;
  title: string;
  value?: string;
  valueTone?: 'success' | 'error';
  description?: string;
  onOpen: (id: string) => void;
}) {
  return <MachineRow {...row} onPress={() => onOpen(id)} />;
});

export function MachineField({ label, stacked = false, ...props }: TextInputProps & { label: string; stacked?: boolean }) {
  const c = useSettingsColors();
  return <View style={[rowStyles.field, stacked && rowStyles.stacked, { borderTopColor: c.border }]}>
    <Text style={[stacked ? rowStyles.description : rowStyles.label, { color: stacked ? c.muted : c.text }]}>{label}</Text>
    <TextInput autoCapitalize="none" autoCorrect={false} {...props} accessibilityLabel={label}
      placeholderTextColor={c.faint} style={[rowStyles.input, stacked && rowStyles.stackedInput, { color: c.text }]} />
  </View>;
}

export function MachineHelp({ children }: { children: ReactNode }) {
  const c = useSettingsColors();
  return <Text style={[rowStyles.help, { color: c.muted }]}>{children}</Text>;
}

const rowStyles = StyleSheet.create((theme) => ({
  row: { minHeight: 56, flexDirection: 'row', alignItems: 'center', paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], gap: theme.base.space[3], borderTopWidth: 1 },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[1] },
  label: { fontSize: theme.base.text.base },
  titleRow: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: theme.base.space[2] },
  badge: { fontSize: theme.base.text.xs, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full, overflow: 'hidden' },
  description: { fontSize: theme.base.text.xs, lineHeight: 19 },
  value: { fontSize: theme.base.text.sm, maxWidth: '50%', flexShrink: 1, textAlign: 'right' },
  field: { minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2], borderTopWidth: 1 },
  stacked: { alignItems: 'stretch', flexDirection: 'column', gap: theme.base.space[0.5] },
  input: { flex: 1, minWidth: 0, minHeight: 44, fontSize: theme.base.text.base, textAlign: 'right', paddingVertical: theme.base.space[2] },
  stackedInput: { flex: 0, textAlign: 'left' },
  help: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.xs, lineHeight: 19 },
}));

const announced = (...parts: (string | undefined)[]) => {
  const text = parts.filter(Boolean).join(', ');
  return text ? { text } : undefined;
};
