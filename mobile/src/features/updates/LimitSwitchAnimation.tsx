import { Fragment, useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, FadeOut, useAnimatedStyle, useReducedMotion, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { providerName, type LimitSwitchHarness } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `troca-automatica-agentes`: conta Claude bate 100%, a troca percorre a ordem configurada
// (`Claude → Antigravity → Codex → Kimi`) e a conversa segue na mesma sessão com o divisor de contexto.
const CYCLE = 6.4;
const ROUTING = 1.8;
const CONTINUED = 3.8;
const STEPS = [ROUTING, CONTINUED] as const;
// Movimento reduzido: o desfecho com a ordem e a conversa mantida na mesma sessão.
const STILL = 4.6;
const ORDER: readonly LimitSwitchHarness[] = ['claude', 'antigravity', 'codex', 'kimi'];

export type LimitSwitchStep = 'limit' | 'routing' | 'continued';

/** Passo do roteiro no instante `t` (em segundos dentro do ciclo). */
export function stepAt(t: number): LimitSwitchStep {
  if (t >= CONTINUED) return 'continued';
  if (t >= ROUTING) return 'routing';
  return 'limit';
}

export function LimitSwitchAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');

  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);

  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);

  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const step = stepAt(t);
  const enter = still ? undefined : FadeIn.duration(220);
  const exit = still ? undefined : FadeOut.duration(160);
  const compact = width < 320;
  const claudeName = providerName('claude');
  const agyName = providerName('antigravity');

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width }]}
    >
      <View style={[styles.card, { backgroundColor: superficie(theme, 0.85), borderColor: theme.tokens.border.subtle }]}>
        <View style={styles.cardHeader}>
          <Text style={[styles.cardTitle, { color: theme.tokens.text.muted }]} numberOfLines={1}>
            {m.limit_switch_order_title()}
          </Text>
          <Text
            style={[styles.quota, { color: step === 'limit' ? theme.tokens.status.error : theme.tokens.status.success }]}
            numberOfLines={1}
          >
            {m.limit_switch_account_quota_pct({ pct: step === 'limit' ? 100 : 18 })}
          </Text>
        </View>
        <View style={styles.orderRow}>
          {ORDER.map((harness, idx) => {
            const exhausted = harness === 'claude';
            const picked = harness === 'antigravity' && step !== 'limit';
            return (
              <Fragment key={harness}>
                {idx > 0 ? <Icon name="ArrowRight" size={11} color={theme.tokens.text.muted} /> : null}
                <HarnessPill
                  harness={harness}
                  label={providerName(harness)}
                  compact={compact}
                  exhausted={exhausted}
                  picked={picked}
                  still={still}
                />
              </Fragment>
            );
          })}
        </View>
      </View>

      {/* Altura reservada para o desfecho: o cartão não pula entre os degraus. */}
      <View style={styles.outcomeArea}>
        {step === 'limit' ? (
          <Animated.View
            key="limit"
            entering={enter}
            exiting={exit}
            style={[styles.limitBanner, { borderColor: theme.tokens.status.warning, backgroundColor: superficie(theme, 0.75) }]}
          >
            <View style={styles.inlineRow}>
              <ProviderGlyph provider="claude" size={16} />
              <Text style={[styles.providerText, { color: theme.tokens.text.primary }]} numberOfLines={1}>{claudeName}</Text>
              <Text style={[styles.metaText, { color: theme.tokens.status.error }]} numberOfLines={1}>
                {m.limit_switch_account_quota_pct({ pct: 100 })}
              </Text>
            </View>
            <View style={styles.inlineRow}>
              <Icon name="Info" size={13} color={theme.tokens.status.warning} />
              <Text style={[styles.metaText, { color: theme.tokens.status.warning }]} numberOfLines={1}>
                {m.news_limit_switch_limit_hit()}
              </Text>
            </View>
          </Animated.View>
        ) : step === 'routing' ? (
          <Animated.View
            key="routing"
            entering={enter}
            exiting={exit}
            style={[styles.routingBand, { borderColor: theme.tokens.border.subtle }]}
          >
            <View style={styles.inlineRow}>
              <Icon name="RefreshCw" size={13} color={theme.tokens.accent.base} />
              <Text style={[styles.routingTitle, { color: theme.tokens.accent.base }]} numberOfLines={1}>
                {m.handoff_running()}
              </Text>
            </View>
            <View style={styles.inlineRow}>
              <ProviderGlyph provider="claude" size={14} />
              <Text style={[styles.routeLabel, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{claudeName}</Text>
              <Icon name="ArrowRight" size={12} color={theme.tokens.text.muted} />
              <ProviderGlyph provider="antigravity" size={14} />
              <Text style={[styles.routeLabel, { color: theme.tokens.text.primary }]} numberOfLines={1}>{agyName}</Text>
            </View>
          </Animated.View>
        ) : (
          <Animated.View key="continued" entering={enter} exiting={exit} style={styles.continuedBox}>
            <View style={styles.dividerRow}>
              <View style={[styles.rule, { backgroundColor: theme.tokens.border.subtle }]} />
              <Icon name="RefreshCw" size={12} color={theme.tokens.text.muted} />
              <Text style={[styles.dividerTitle, { color: theme.tokens.text.muted }]} numberOfLines={1}>
                {m.handoff_divider()}
              </Text>
              <View style={[styles.rule, { backgroundColor: theme.tokens.border.subtle }]} />
            </View>
            <View style={styles.inlineRow}>
              <ProviderGlyph provider="claude" size={14} />
              <Text style={[styles.routeLabel, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{claudeName}</Text>
              <Icon name="ArrowRight" size={12} color={theme.tokens.text.muted} />
              <ProviderGlyph provider="antigravity" size={14} />
              <Text style={[styles.routeLabel, { color: theme.tokens.text.primary }]} numberOfLines={1}>{agyName}</Text>
            </View>
            <View style={styles.inlineRow}>
              <Icon name="CircleCheck" size={13} color={theme.tokens.status.success} />
              <Text style={[styles.metaText, { color: theme.tokens.status.success }]} numberOfLines={1}>
                {m.news_limit_switch_same_session()}
              </Text>
            </View>
          </Animated.View>
        )}
      </View>
    </View>
  );
}

/** Pílula de cada agente na trilha: ganha leve destaque na thread de UI quando escolhida. */
function HarnessPill({
  harness,
  label,
  compact,
  exhausted,
  picked,
  still,
}: {
  harness: LimitSwitchHarness;
  label: string;
  compact: boolean;
  exhausted: boolean;
  picked: boolean;
  still: boolean;
}) {
  const { theme } = useUnistyles();
  const animStyle = useAnimatedStyle(() => ({
    transform: [{ scale: still ? (picked ? 1.03 : 1) : withTiming(picked ? 1.03 : 1, { duration: 180 }) }],
    opacity: still ? (exhausted ? 0.85 : 1) : withTiming(exhausted ? 0.85 : 1, { duration: 180 }),
  }), [picked, exhausted, still]);
  const borderColor = picked
    ? theme.tokens.accent.base
    : exhausted
      ? theme.tokens.status.error
      : theme.tokens.border.subtle;
  const textColor = picked
    ? theme.tokens.text.primary
    : exhausted
      ? theme.tokens.status.error
      : theme.tokens.text.secondary;

  return (
    <Animated.View style={[styles.pill, { borderColor, backgroundColor: superficie(theme, 0.7) }, animStyle]}>
      <ProviderGlyph provider={harness} size={14} />
      {!compact || picked || exhausted ? (
        <Text style={[styles.pillText, { color: textColor }]} numberOfLines={1}>{label}</Text>
      ) : null}
    </Animated.View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    minHeight: 162,
    gap: theme.base.space[2],
    padding: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderCurve: 'continuous',
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.6),
    overflow: 'hidden',
    justifyContent: 'space-between',
  },
  card: {
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[2],
    gap: theme.base.space[2],
    borderRadius: theme.base.radius.sm,
    borderCurve: 'continuous',
    borderWidth: 1,
  },
  cardHeader: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: theme.base.space[2],
  },
  cardTitle: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  quota: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.medium,
  },
  orderRow: {
    flexDirection: 'row',
    alignItems: 'center',
    flexWrap: 'wrap',
    gap: theme.base.space[1],
  },
  pill: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingHorizontal: theme.base.space[1.5],
    paddingVertical: theme.base.space[1],
    borderRadius: theme.base.radius.sm,
    borderWidth: 1,
  },
  pillText: {
    fontSize: theme.base.text.xxs,
    fontWeight: theme.base.weight.medium,
  },
  outcomeArea: {
    minHeight: 62,
    justifyContent: 'center',
  },
  limitBanner: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    flexWrap: 'wrap',
    gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.sm,
    borderWidth: 1,
  },
  routingBand: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    flexWrap: 'wrap',
    gap: theme.base.space[2],
    paddingVertical: theme.base.space[2],
    borderTopWidth: 1,
  },
  routingTitle: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  continuedBox: {
    alignItems: 'center',
    gap: theme.base.space[1.5],
  },
  dividerRow: {
    width: '100%',
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
  },
  rule: {
    flex: 1,
    height: 1,
  },
  dividerTitle: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.medium,
  },
  inlineRow: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
  },
  providerText: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
  routeLabel: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.medium,
  },
  metaText: {
    fontSize: theme.base.text.xxs,
    fontWeight: theme.base.weight.medium,
  },
}));
