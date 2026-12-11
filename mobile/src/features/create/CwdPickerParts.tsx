import { useState, type ReactNode } from 'react';
import { Pressable, Text, TextInput, View, type TextInputProps } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { INK } from '../../theme/scale';
import { useSettingsColors } from '../config/colors';
import * as m from '@hangar/core/src/paraglide/messages';

// Peças do seletor de pasta da Nova sessão: o CwdPicker e a animação da novidade `nova-pasta-raiz` desenham as
// mesmas. `highlighted` mostra o toque na animação, sem dedo de verdade. O texto digitado fica no formulário: cada
// tecla redesenha só ele, não a lista de pastas.

type Colors = ReturnType<typeof useSettingsColors>;

/** Altura da linha de pasta do menu compacto: nome e, embaixo, quando foi mexida. */
export const C_ROW = 56;

export function RootChip({ name, on, onPress }: { name: string; on: boolean; onPress?: () => void }) {
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityState={{ selected: on }}
               hitSlop={{ top: 6, bottom: 6 }} style={[styles.chip, on && styles.chipOn]}>
      <Text style={[styles.chipTxt, on && styles.chipTxtOn]} numberOfLines={1}>{name}</Text>
    </Pressable>
  );
}

/** "+" no fim das raízes: acrescenta uma pasta ao `scan_roots` do servidor. */
export function AddRootChip({ open, onPress }: { open: boolean; onPress?: () => void }) {
  const c = useSettingsColors();
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={m.native_create_add_root()}
               accessibilityState={{ expanded: open }} hitSlop={6}
               style={({ pressed }) => [styles.chip, styles.chipAdd, (open || pressed) && { backgroundColor: c.hover }]}>
      <Icon name="Plus" size={14} color={c.muted} />
    </Pressable>
  );
}

/** Botão "Nova pasta". */
export function NewFolderButton({ open, minHeight, onPress, highlighted = false }: {
  open: boolean; minHeight: number; onPress?: () => void; highlighted?: boolean;
}) {
  const c = useSettingsColors();
  const slop = (44 - minHeight) / 2;
  return (
    <Pressable onPress={onPress} accessibilityRole="button"
               accessibilityState={{ expanded: open }} hitSlop={{ top: slop, bottom: slop }}
               style={({ pressed }) => [styles.ghost, { minHeight }, (pressed || highlighted) && { backgroundColor: c.hover }]}>
      <Icon name="FolderPlus" size={14} color={c.muted} />
      <Text style={[styles.ghostTxt, { color: c.muted }]}>{m.arquivo_nova_pasta()}</Text>
    </Pressable>
  );
}

/** Campo dos formulários do seletor, nas cores do menu compacto (as mesmas da tela de PC). */
export function FormInput({ error, mono = false, style, ...props }: TextInputProps & { error: boolean; mono?: boolean }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return (
    <TextInput
      placeholderTextColor={c.faint}
      autoCapitalize="none"
      autoCorrect={false}
      {...props}
      style={[styles.formInput, mono && styles.formMono,
        { backgroundColor: c.inset, color: c.text, borderColor: error ? theme.tokens.status.error : c.border }, style]}
    />
  );
}

export function FormButton({ label, primary = false, disabled = false, busy = false, highlighted = false, onPress }: {
  label: string; primary?: boolean; disabled?: boolean; busy?: boolean; highlighted?: boolean; onPress?: () => void;
}) {
  const c = useSettingsColors();
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button"
               accessibilityState={primary ? { disabled, busy } : undefined} hitSlop={{ top: 6, bottom: 6 }}
               style={({ pressed }) => {
                 const down = pressed || highlighted;
                 return primary
                   ? [styles.formBtn, { backgroundColor: c.accent }, down && styles.pressed, disabled && styles.disabled]
                   : [styles.formBtn, down && { backgroundColor: c.hover }, disabled && styles.disabled];
               }}>
      <Text style={[styles.formBtnTxt, primary ? styles.primaryTxt : { color: c.muted }]}>{label}</Text>
    </Pressable>
  );
}

export function FormError({ text }: { text: string }) {
  return text ? <Text style={styles.formError} accessibilityRole="alert">{text}</Text> : null;
}

/** Linha "Nova pasta": nome, Cancelar, Criar, o erro e onde a pasta vai nascer. */
export function NewFolderForm({ name, error, busy, where, onEdit, onCancel, onSubmit, creating = false }: {
  // Nome fixo (animação): sem foco nem edição.
  name?: string;
  error: string; busy: boolean; where: string;
  onEdit?: () => void; onCancel?: () => void; onSubmit?: (name: string) => void;
  // Criar apertado, na animação.
  creating?: boolean;
}) {
  const c = useSettingsColors();
  const [typed, setTyped] = useState('');
  const live = name === undefined;
  const value = name ?? typed;
  const valid = !!value.trim() && !busy;
  const submit = () => onSubmit?.(value.trim());
  return (
    <View style={styles.form}>
      <View style={styles.formRow}>
        <FormInput
          error={!!error}
          value={value}
          onChangeText={(text) => { setTyped(text); onEdit?.(); }}
          onSubmitEditing={submit}
          placeholder={m.arquivo_nova_pasta_nome()}
          accessibilityLabel={m.arquivo_nova_pasta_nome()}
          autoFocus={live}
          editable={live && !busy}
          returnKeyType="done"
          style={styles.grow}
        />
        <FormButton label={m.comum_cancelar()} disabled={busy} onPress={onCancel} />
        <FormButton label={m.arquivo_criar_pasta()} primary disabled={!valid} busy={busy} highlighted={creating} onPress={submit} />
      </View>
      <FormError text={error} />
      <Text style={[styles.formHint, { color: c.faint }]} numberOfLines={1} ellipsizeMode="head">{where}</Text>
    </View>
  );
}

/** "Adicionar pasta à lista": o caminho, que vira uma raiz do `scan_roots` da máquina. */
export function AddRootForm({ machine, error, busy, onEdit, onCancel, onSubmit }: {
  machine: string; error: string; busy: boolean; onEdit: () => void; onCancel: () => void; onSubmit: (path: string) => void;
}) {
  const c = useSettingsColors();
  const [path, setPath] = useState('');
  const valid = !!path.trim() && !busy;
  const submit = () => onSubmit(path.trim());
  return (
    <View style={[styles.rootForm, { borderColor: c.border }]}>
      <Text style={[styles.rootFormTitle, { color: c.text }]}>{m.native_create_add_root()}</Text>
      <Text style={[styles.rootFormHelp, { color: c.muted }]}>{m.native_create_add_root_help({ maquina: machine })}</Text>
      <FormInput
        error={!!error}
        mono
        value={path}
        onChangeText={(text) => { setPath(text); onEdit(); }}
        onSubmitEditing={submit}
        placeholder={m.mobile_create_add_root_path()}
        accessibilityLabel={m.mobile_create_add_root_path()}
        spellCheck={false}
        autoFocus
        editable={!busy}
        returnKeyType="done"
      />
      <FormError text={error} />
      <View style={styles.rootFormActions}>
        <FormButton label={m.comum_cancelar()} disabled={busy} onPress={onCancel} />
        <FormButton label={m.native_create_add_root_add()} primary disabled={!valid} busy={busy} onPress={submit} />
      </View>
    </View>
  );
}

/** Linha de pasta do menu compacto; `place` (busca) troca o detalhe de git e data pelo lugar da pasta. As cores vêm
 * de quem desenha a lista, uma vez para todas as linhas. */
export function CompactFolderRow({ c, name, selected, isGit, when, place, badge, onPress, onDrill }: {
  c: Colors; name: string; selected: boolean; isGit?: boolean; when?: string; place?: string; badge?: ReactNode;
  onPress?: () => void; onDrill?: () => void;
}) {
  return (
    <View style={[styles.rowWrap, selected && { backgroundColor: c.accentDim }]}>
      <Pressable
        onPress={onPress}
        accessibilityRole="button"
        accessibilityLabel={name}
        accessibilityState={{ selected }}
        style={({ pressed }) => [styles.row, pressed && !selected && { backgroundColor: c.hover }]}
      >
        <Icon name="Folder" size={18} color={c.accent} />
        <View style={styles.rowText}>
          <Text style={[styles.rowName, { color: c.text }]} numberOfLines={1} ellipsizeMode="tail">{name}</Text>
          {place !== undefined ? <Text style={[styles.place, { color: c.muted }]} numberOfLines={1}>{place}</Text>
            : isGit || when ? (
              <View style={styles.meta}>
                {isGit ? <Icon name="GitBranch" size={11} color={c.faint} /> : null}
                {when ? <Text style={[styles.when, { color: c.faint }]} numberOfLines={1}>{when}</Text> : null}
              </View>
            ) : null}
        </View>
      </Pressable>
      {badge}
      <Pressable onPress={onDrill} style={({ pressed }) => [styles.drill, pressed && { backgroundColor: c.hover }]}
                 accessibilityRole="button" accessibilityLabel={m.native_create_open({ nome: name })}>
        <Icon name="ChevronRight" size={14} color={c.faint} />
      </Pressable>
    </View>
  );
}

export function CompactRowSeparator() {
  const c = useSettingsColors();
  return <View style={[styles.sep, { backgroundColor: c.border }]} />;
}

const styles = StyleSheet.create((theme) => ({
  chip: {
    height: 32,
    paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    justifyContent: 'center',
  },
  chipOn: { backgroundColor: theme.tokens.accent.dim, borderColor: theme.tokens.accent.base },
  chipTxt: { fontSize: theme.base.text.xs, color: theme.tokens.text.primary },
  chipTxtOn: { fontWeight: theme.base.weight.medium },
  chipAdd: { width: 32, paddingHorizontal: 0, alignItems: 'center' },
  ghost: { minHeight: 36, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  ghostTxt: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  form: { gap: theme.base.space[1.5] },
  formRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  formInput: {
    minWidth: 0,
    height: 40,
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.sm,
    borderWidth: 1,
    fontSize: theme.base.text.sm,
  },
  formMono: { fontFamily: theme.base.fontMono },
  grow: { flex: 1 },
  formBtn: { minHeight: 36, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.sm, justifyContent: 'center' },
  formBtnTxt: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  formError: { fontSize: theme.base.text.xs, color: theme.tokens.status.error },
  formHint: { fontSize: theme.base.text.xs },
  primaryTxt: { color: INK.onAccent },
  rootForm: { gap: theme.base.space[1.5], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderWidth: 1 },
  rootFormTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  rootFormHelp: { fontSize: theme.base.text.xs },
  rootFormActions: { flexDirection: 'row', alignItems: 'center', justifyContent: 'flex-end', gap: theme.base.space[2] },
  pressed: { opacity: 0.85 },
  disabled: { opacity: 0.5 },
  rowWrap: { flexDirection: 'row', alignItems: 'center', borderRadius: theme.base.radius.md },
  row: { flex: 1, minWidth: 0, height: C_ROW, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[2], borderRadius: theme.base.radius.md },
  rowText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  meta: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  rowName: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  place: { flex: 1, minWidth: 0, fontSize: theme.base.text.xs },
  when: { flexShrink: 1, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  drill: { width: 44, height: C_ROW, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  // Recuo até o texto: 8 de margem + ícone 18 + gap 12.
  sep: { height: StyleSheet.hairlineWidth, marginLeft: theme.base.space[10] - theme.base.space[0.5] },
}));
