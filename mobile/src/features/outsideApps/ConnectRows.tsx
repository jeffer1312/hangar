import type { ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { FadeInDown, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { OUTSIDE_APPS, outsideAppName, type OutsideAppKind, type OutsideRequest } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MainButton } from '../mainMachine/Buttons';
import { OUT, Reveal } from '../mainMachine/Stage';
import { AppLogo } from './AppLogo';
import { whereText, type Ability } from './model';

function Enter({ index, children }: { index: number; children: ReactNode }) {
  const still = useReducedMotion();
  return <Animated.View entering={still ? undefined : FadeInDown.duration(450).delay(100 + index * 60).easing(OUT).withInitialValues({ transform: [{ translateY: 12 }] })}>{children}</Animated.View>;
}

export function ConnectedPill() {
  const { theme } = useUnistyles();
  const { success } = theme.tokens.status;
  return <Text numberOfLines={1} style={[styles.pill, { color: success, backgroundColor: withAlpha(success, 0.15) }]}>{m.outside_apps_connected()}</Text>;
}

/** Uma linha por app, com rádio; tocar no escolhido solta a escolha. */
export function AppChoice({ kind, connected, onPick }: { kind: OutsideAppKind | null; connected: readonly OutsideAppKind[]; onPick: (kind: OutsideAppKind) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const accent = theme.tokens.accent.base;
  return <>{OUTSIDE_APPS.map((app, index) => {
    const on = app.kind === kind;
    const has = connected.includes(app.kind);
    const where = whereText(app.kind);
    return <Enter key={app.kind} index={index}>
      <Pressable accessibilityRole="radio" accessibilityLabel={outsideAppName(app)} accessibilityValue={{ text: has ? `${m.outside_apps_connected()}. ${where}` : where }}
        accessibilityState={{ checked: on }} onPress={() => onPick(app.kind)}
        style={({ pressed }) => [styles.row, { borderColor: c.border, backgroundColor: pressed ? c.hover : theme.tokens.fillSubtle }]}>
        <Reveal on={on} from={1} duration={180} style={[StyleSheet.absoluteFill, styles.rowOn, { borderColor: accent, backgroundColor: withAlpha(accent, 0.15) }]} />
        <View style={styles.logo}><AppLogo kind={app.kind} size={26} /></View>
        <View style={styles.texts}>
          <Text style={[styles.name, { color: c.text }]}>{outsideAppName(app)}</Text>
          <Text style={[styles.small, { color: c.muted }]}>{where}</Text>
        </View>
        {has ? <ConnectedPill /> : null}
        <View style={[styles.radio, { borderColor: c.faint }]}>
          <Reveal on={on} from={0.6} style={[styles.radioOn, { backgroundColor: accent }]}><Icon name="Check" size={13} color={theme.ink.onAction} /></Reveal>
        </View>
      </Pressable>
    </Enter>;
  })}</>;
}

/** Uma permissão: o certo fica verde quando a chave dela chega, `delay` depois de autorizar. */
export function AbilityRow({ ability, index, on, delay }: { ability: Ability; index: number; on: boolean; delay: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { success } = theme.tokens.status;
  return <Enter index={index}>
    <View accessible accessibilityLabel={`${ability.name()}, ${ability.hint()}`} style={[styles.row, { borderColor: c.border, backgroundColor: theme.tokens.fillSubtle }]}>
      <View style={styles.logo}><Icon name={ability.icon} size={21} color={c.muted} /></View>
      <View style={styles.texts}>
        <Text style={[styles.name, { color: c.text }]}>{ability.name()}</Text>
        <Text style={[styles.small, { color: c.muted }]}>{ability.hint()}</Text>
      </View>
      <View style={[styles.check, { backgroundColor: theme.tokens.fillSubtle }]}>
        <Icon name="Check" size={15} color={c.faint} />
        <Reveal on={on} spring from={0.7} delay={delay} style={[StyleSheet.absoluteFill, styles.check, { backgroundColor: theme.tokens.bg.base }]}>
          <View style={[StyleSheet.absoluteFill, styles.check, { backgroundColor: withAlpha(success, 0.2) }]} />
          <Icon name="Check" size={15} color={success} />
        </Reveal>
      </View>
    </View>
  </Enter>;
}

/** Um pedido entre vários: a pessoa reconhece o dela pelo código. */
export function RequestRow({ request, busy, disabled, onAllow }: { request: OutsideRequest; busy: boolean; disabled: boolean; onAllow: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const code = m.outside_apps_code({ code: request.code });
  const host = m.outside_apps_returns_to({ host: request.returns_to });
  return <View style={[styles.row, { borderColor: c.border, backgroundColor: theme.tokens.fillSubtle }]}>
    <View accessible accessibilityLabel={`${code}, ${request.name}, ${host}`} style={styles.texts}>
      <Text style={[styles.name, { color: c.text }]}>{code}</Text>
      <Text style={[styles.small, { color: c.muted }]}>{[request.name, host].filter(Boolean).join(' · ')}</Text>
    </View>
    <View style={styles.allow}><MainButton compact label={m.outside_apps_allow()} look={busy ? 'busy' : disabled ? 'off' : 'accent'} onPress={disabled ? undefined : onAllow} /></View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  row: { minHeight: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], marginBottom: theme.base.space[2], paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  rowOn: { borderWidth: 1.5, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  logo: { width: 26, alignItems: 'center' },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  pill: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5],
    borderRadius: theme.base.radius.full, overflow: 'hidden' },
  radio: { width: 22, height: 22, borderWidth: 2, borderRadius: theme.base.radius.full },
  radioOn: { position: 'absolute', top: -2, left: -2, width: 22, height: 22, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  check: { width: 26, height: 26, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  allow: { flexDirection: 'row', width: 124 },
}));
