import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { getGroupTag, GROUP_TAG_MAX, groupColor, groupTagLabelOk, setGroupTag, TAG_COLORS, TAG_COLOR_HEX,
  type GroupTag, type Server, type TagColor } from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { superficie } from '../../theme/superficie';
import { COLOR_LABEL } from '../tags/tagVisuals';
import * as m from '@hangar/core/src/paraglide/messages';

/** Sessão do grupo por onde a etiqueta é lida e gravada (o servidor dela leva até a máquina dona). */
export type GroupTagTarget = { server: Server; name: string; gid: string; tag: GroupTag | null };

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Etiqueta do grupo: texto curto e cor, gravados no grupo e vistos em todas as máquinas e nos dois apps. */
export function GroupTagSheet({ target, onClose }: { target: GroupTagTarget | null; onClose: () => void }) {
  return (
    <Sheet open={!!target} sizes={['auto']} onDismiss={onClose}>
      {target ? <TagForm key={`${target.server.id}::${target.name}`} target={target} onClose={onClose} /> : null}
    </Sheet>
  );
}

function TagForm({ target, onClose }: { target: GroupTagTarget; onClose: () => void }) {
  const { theme } = useUnistyles();
  const { server, name } = target;
  const [label, setLabel] = useState(target.tag?.label ?? '');
  const [color, setColor] = useState<TagColor | null>(target.tag?.color ?? null);
  // A etiqueta que o grupo tem: a lida agora vence a da lista, que pode estar uma volta atrás.
  const [stored, setStored] = useState<GroupTag | null>(target.tag);
  const [phase, setPhase] = useState<'loading' | 'ready' | 'saving'>('loading');
  const [error, setError] = useState('');
  const alive = useRef(true);
  // Remontada (StrictMode, Fast Refresh), a folha volta a aceitar as respostas.
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  // A lista pode estar uma volta atrás: a etiqueta vale a que o grupo tem agora. Servidor sem o campo fica com a da lista.
  useEffect(() => {
    getGroupTag(name, server)
      .then((tag) => {
        if (!alive.current || tag === undefined) return;
        setStored(tag);
        setLabel(tag?.label ?? '');
        setColor(tag?.color ?? null);
      }, (e: unknown) => { if (alive.current) setError(message(e)); })
      .finally(() => { if (alive.current) setPhase('ready'); });
  }, [server, name]);

  const clean = label.trim();
  const valid = groupTagLabelOk(clean);
  const busy = phase !== 'ready';
  const send = async (tag: GroupTag) => {
    setPhase('saving');
    setError('');
    try {
      const saved = await setGroupTag(name, tag, server);
      if (!alive.current) return;
      if (!saved) { haptic.error(); setError(m.group_tag_server_outdated()); return; }
      toast.ok(m.group_tag_saved());
      onClose();
    } catch (e) {
      if (!alive.current) return;
      haptic.error();
      setError(message(e));
    } finally {
      if (alive.current) setPhase('ready');
    }
  };
  const pick = (next: TagColor | null) => { haptic.selection(); setColor(next); };
  const swatch = (value: TagColor | null) => {
    const selected = color === value;
    const hex = TAG_COLOR_HEX[value ?? groupColor(target.gid, null)];
    return (
      <Pressable key={value ?? 'auto'} onPress={() => pick(value)} disabled={busy} style={styles.swatchTarget}
        accessibilityRole="radio" accessibilityLabel={value ? COLOR_LABEL[value]() : m.group_tag_color_auto()}
        accessibilityState={{ selected, checked: selected, disabled: busy }}>
        <View style={[styles.swatch, value ? { backgroundColor: hex } : [styles.auto, { borderColor: hex }],
          selected && { borderWidth: 2, borderColor: theme.tokens.text.primary }]} />
      </Pressable>
    );
  };

  return (
    <KeyboardAvoidingView behavior="padding" automaticOffset>
      <View style={styles.inner}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="header">{m.group_tag_title()}</Text>
        {phase === 'loading' ? (
          <View style={styles.loading}>
            <ActivityIndicator color={theme.tokens.text.muted} />
            <Text style={[styles.hint, { color: theme.tokens.text.muted }]}>{m.group_tag_loading()}</Text>
          </View>
        ) : null}
        <TextInput
          value={label}
          onChangeText={(v) => { setError(''); setLabel(v); }}
          editable={!busy}
          placeholder={m.group_tag_placeholder()}
          placeholderTextColor={theme.tokens.text.muted}
          accessibilityLabel={m.group_tag_title()}
          autoCapitalize="none"
          autoCorrect={false}
          returnKeyType="done"
          style={[styles.input, { color: theme.tokens.text.primary, backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.subtle }]}
        />
        <Text style={[styles.hint, { color: valid ? theme.tokens.text.muted : theme.tokens.status.error }]}>
          {m.group_tag_limit({ max: GROUP_TAG_MAX })}
        </Text>
        <Text style={[styles.hint, { color: theme.tokens.text.secondary }]}>{m.group_tag_color()}</Text>
        <View style={styles.swatches} accessibilityRole="radiogroup" accessibilityLabel={m.group_tag_color()}>
          {swatch(null)}
          {TAG_COLORS.map(swatch)}
        </View>
        {error ? <Text style={[styles.hint, { color: theme.tokens.status.error }]} accessibilityRole="alert" selectable>{error}</Text> : null}
        <View style={styles.buttons}>
          {stored?.label || stored?.color ? (
            <Pressable onPress={() => void send({ label: null, color: null })} disabled={busy} style={styles.button} accessibilityRole="button">
              <Text style={{ color: busy ? theme.tokens.text.muted : theme.tokens.status.error }}>{m.group_tag_remove()}</Text>
            </Pressable>
          ) : null}
          <Pressable onPress={() => void send({ label: clean || null, color })} disabled={busy || !valid}
            style={styles.button} accessibilityRole="button" accessibilityLabel={m.group_tag_save()}>
            {phase === 'saving' ? <ActivityIndicator color={theme.tokens.accent.base} /> : <Icon name="Check" size={16} color={theme.tokens.accent.base} />}
            <Text style={{ color: busy || !valid ? theme.tokens.text.muted : theme.tokens.accent.base, fontWeight: theme.base.weight.semibold }}>
              {m.group_tag_save()}
            </Text>
          </Pressable>
        </View>
      </View>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create((theme) => ({
  inner: { padding: theme.base.space[4], gap: theme.base.space[3] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  loading: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  input: { minHeight: 44, borderRadius: theme.base.radius.md, borderWidth: 1, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.base },
  hint: { fontSize: theme.base.text.xs },
  swatches: { flexDirection: 'row', flexWrap: 'wrap' },
  swatchTarget: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  swatch: { width: 24, height: 24, borderRadius: theme.base.radius.full },
  auto: { borderWidth: 1.5, borderStyle: 'dashed' },
  buttons: { flexDirection: 'row', justifyContent: 'flex-end', gap: theme.base.space[2] },
  button: { minHeight: 44, paddingHorizontal: theme.base.space[3], justifyContent: 'center', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
}));
