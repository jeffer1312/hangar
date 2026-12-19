import type { ReactNode } from 'react';
import { Pressable, Text, View, type LayoutChangeEvent } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { PermissionPolicy } from '@hangar/core';
import { Spinner, Tap, usePalette } from '../assistant/AssistantPageParts';
import { withAlpha } from '../config/colors';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

// Peças da página de Integrações no desenho de cartões (o mesmo da Memória e da Assistente no celular).

/** Cartão da pilha: superfície do vidro, fio e raio grande. `tone` pinta a borda de aviso ou de erro. */
export function Card({ children, tone, compact = false }: {
  children: ReactNode; tone?: 'warning' | 'danger'; compact?: boolean;
}) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const toneColor = tone === 'warning' ? theme.tokens.status.warning : tone === 'danger' ? theme.tokens.status.error : null;
  return (
    <View style={[styles.card, compact && styles.compact, {
      backgroundColor: toneColor ? withAlpha(toneColor, 0.08) : p.s1,
      borderColor: toneColor ? withAlpha(toneColor, 0.45) : p.line,
    }]}>
      {children}
    </View>
  );
}

/** Título de seção fora dos cartões, com a linha que explica. */
export function SectionHead({ title, hint, onLayout, right }: {
  title: string; hint?: string; onLayout?: (e: LayoutChangeEvent) => void; right?: ReactNode;
}) {
  const p = usePalette();
  return (
    <View onLayout={onLayout} style={styles.head}>
      <View style={styles.headTexts}>
        <Text style={[styles.headTitle, { color: p.ink }]} accessibilityRole="header">{title}</Text>
        {hint ? <Text style={[styles.headHint, { color: p.sub }]}>{hint}</Text> : null}
      </View>
      {right}
    </View>
  );
}

/** Botão do mock com rótulo de leitor de tela próprio: vários "Conectar" na tela dizem de qual serviço são. */
export function ActionButton({ label, a11yLabel, onPress, kind = 'plain', disabled, busy, danger }: {
  label: string; a11yLabel?: string; onPress: () => void; kind?: 'plain' | 'ghost' | 'primary'; disabled?: boolean; busy?: boolean;
  danger?: boolean;
}) {
  const p = usePalette();
  const look = kind === 'primary' ? { backgroundColor: p.acc, borderColor: p.acc }
    : kind === 'ghost' ? { backgroundColor: 'transparent', borderColor: 'transparent' } : { backgroundColor: p.s2, borderColor: p.line2 };
  const color = danger ? p.danger : kind === 'primary' ? p.onAcc : kind === 'ghost' ? p.acc2 : p.ink;
  return (
    <Tap onPress={onPress} disabled={disabled || busy} label={a11yLabel ?? label} hitSlop={4}
      style={[styles.btn, look, (disabled || busy) && styles.dim]}>
      {busy ? <Spinner size={12} /> : null}
      <Text style={[styles.btnText, { color }]} numberOfLines={1}>{label}</Text>
    </Tap>
  );
}

const POLICIES: { v: PermissionPolicy; title: () => string; body: () => string }[] = [
  { v: 'read_only', title: m.integrations_policy_read_only, body: m.integrations_policy_read_only_body },
  { v: 'read_free_ask_write', title: m.integrations_policy_ask_write_title, body: m.integrations_policy_ask_write_body },
  { v: 'allow_all', title: m.integrations_policy_allow_all, body: m.integrations_policy_allow_all_body },
];

/** O que a integração pode fazer: um cartão por opção, com o que cada uma deixa. */
export function PolicyOptions({ value, onChange, disabled, label }: {
  value: PermissionPolicy; onChange: (policy: PermissionPolicy) => void; disabled?: boolean; label: string;
}) {
  const p = usePalette();
  return (
    <View style={styles.options} accessibilityRole="radiogroup" accessibilityLabel={label}>
      {POLICIES.map((opt) => {
        const on = value === opt.v;
        return (
          <Tap key={opt.v} role="radio" checked={on} label={opt.title()} disabled={disabled} scale={0.98}
            onPress={() => { if (!on) { haptic.selection(); onChange(opt.v); } }}
            style={[styles.option, { borderColor: on ? p.accA(0.55) : p.line2, backgroundColor: on ? p.accA(0.1) : 'transparent' }]}>
            <View style={styles.optionHead}>
              <Text style={[styles.optionTitle, { color: p.ink }]}>{opt.title()}</Text>
              <View style={[styles.radio, { borderColor: on ? p.acc : p.line2 }]}>
                {on ? <View style={[styles.radioDot, { backgroundColor: p.acc }]} /> : null}
              </View>
            </View>
            <Text style={[styles.optionBody, { color: p.sub }]}>{opt.body()}</Text>
          </Tap>
        );
      })}
    </View>
  );
}

/** Pílula de filtro: a escolhida no destaque suave. */
export function Chip({ label, selected, onPress }: { label: string; selected: boolean; onPress: () => void }) {
  const p = usePalette();
  return (
    <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ selected }} hitSlop={6}
      onPress={() => { if (!selected) { haptic.selection(); onPress(); } }}
      style={({ pressed }) => [styles.chip, {
        borderColor: selected ? p.accA(0.4) : p.line2,
        backgroundColor: selected ? p.accA(0.16) : pressed ? p.s3 : 'transparent',
      }]}>
      <Text style={[styles.chipText, { color: selected ? p.acc2 : p.sub }]} numberOfLines={1}>{label}</Text>
    </Pressable>
  );
}

/** Passo numerado: o número no quadradinho de destaque, título e a explicação. */
export function StepRow({ n, title, body, icon }: { n: number; title: string; body?: string; icon?: ReactNode }) {
  const p = usePalette();
  return (
    <View style={styles.step}>
      <View style={[styles.stepNum, { backgroundColor: p.accA(0.14), borderColor: p.accA(0.24) }]}>
        {icon ?? <Text style={[styles.stepNumText, { color: p.acc2 }]}>{n}</Text>}
      </View>
      <View style={styles.stepTexts}>
        <Text style={[styles.stepTitle, { color: p.ink }]}>{icon ? `${n}. ${title}` : title}</Text>
        {body ? <Text style={[styles.stepBody, { color: p.sub }]}>{body}</Text> : null}
      </View>
    </View>
  );
}

/** Bolinha de estado ao lado do texto que diz o mesmo. */
export function Dot({ color }: { color: string }) {
  return <View style={[styles.dot, { backgroundColor: color }]} />;
}

/** Fio entre blocos de um mesmo cartão. */
export function Divider() {
  const p = usePalette();
  return <View style={[styles.divider, { backgroundColor: p.line }]} />;
}

const styles = StyleSheet.create((theme) => ({
  card: { borderRadius: theme.base.radius.lg, borderWidth: 1, padding: theme.base.space[4], gap: theme.base.space[3] },
  compact: { paddingVertical: theme.base.space[3], gap: theme.base.space[2] },
  head: { flexDirection: 'row', alignItems: 'flex-end', gap: theme.base.space[3], paddingHorizontal: theme.base.space[1], marginTop: theme.base.space[2] },
  headTexts: { flex: 1, minWidth: 0, gap: theme.base.space[1] },
  headTitle: { ...theme.type.heading },
  headHint: { ...theme.type.meta },
  btn: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5], minHeight: 36,
    paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.sm, borderWidth: 1 },
  btnText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  dim: { opacity: 0.5 },
  chip: { minHeight: 32, justifyContent: 'center', paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.full },
  chipText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  step: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
  stepNum: { width: 28, height: 28, borderRadius: theme.base.radius.sm, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  stepNumText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold },
  stepTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  stepTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  stepBody: { ...theme.type.meta },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  divider: { height: 1, alignSelf: 'stretch' },
  options: { gap: theme.base.space[2] },
  option: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[1] },
  optionHead: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  optionTitle: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  optionBody: { ...theme.type.meta },
  radio: { width: 18, height: 18, borderRadius: theme.base.radius.full, borderWidth: 1.5, alignItems: 'center', justifyContent: 'center' },
  radioDot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
}));
