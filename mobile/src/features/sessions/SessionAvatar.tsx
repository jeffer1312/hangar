import { useContext, useEffect, useMemo } from 'react';
import { View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import Animated, { cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { agentGlyph, sessionCompactPct, sessionContextPct, shownState, subagentsRunning, type AggSession } from '@hangar/core';
import { ContextRing } from '../../chat/ContextRing';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { HangarMark } from '../../ui/HangarMark';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { BotMark } from '../../ui/BotMark';
import { useLoop } from '../../ui/useLoop';
import { useOnScreen } from '../../ui/onScreen';
import Svg, { Circle } from 'react-native-svg';

type AvatarSession = Pick<AggSession, 'provider' | 'engine' | 'limited' | 'status_line' | 'context' | 'awaiting_reply' | 'subagents_running'> & { state: AggSession['state'] | null; helper?: string };

// Abaixo disso o anel não se distingue da borda (filhos do grupo na aba).
const RING_MIN_SIZE = 22;

// `ctxPct`: quem já calculou (a linha da lista) passa; ausente, calcula aqui.
export function SessionAvatar({ session, size = 36, ctxPct: given }: { session: AvatarSession; size?: number; ctxPct?: number | null }) {
  const { theme } = useUnistyles();
  const { limited } = session;
  // Parada com opções em letras na resposta: a marca espera a pessoa, como na pergunta aberta.
  const state = session.state && shownState({ state: session.state, awaiting_reply: session.awaiting_reply });
  const ctxPct = useMemo(() => size < RING_MIN_SIZE ? null : given !== undefined ? given : sessionContextPct(session),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- só os campos lidos
    [size, given, session.status_line, session.context]);
  const working = state === 'working';
  const waiting = state === 'awaiting_input';
  const ready = state === 'idle';
  const glyph = agentGlyph(session);
  const known = glyph && ['claude', 'codex', 'kimi', 'pi', 'omp', 'antigravity', 'opencode'].includes(glyph);
  const accent = theme.tokens.accent.base;
  // Quem trabalha por ela: os subagentes do próprio agente são o robô; as filhas do Hangar, o logo do agente delas.
  const helper = subagentsRunning(session) ? 'bot' : session.helper;
  // O limite fica no selo, como no desktop: o robô só entra sem a ampulheta.
  const limitedBadge = ready && limited;
  // O anel tracejado é de quem trabalha por ela com a sessão quieta: trabalhando, vale a animação dela; esperando, a cor de
  // quem espera; no limite, o laranja.
  // Sem estado (mostrado no fim da linha) não se sabe se ela trabalha, e o anel fica de fora.
  const orbiting = !!helper && !!state && !working && !waiting && !limitedBadge && size >= RING_MIN_SIZE;
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const needsAnimation = (working || orbiting) && !reduced && !paused;
  const { ref: screenRef, onLayout: onScreenLayout, visible } = useOnScreen(needsAnimation);
  const pulse = useSharedValue(0);
  const turn = useSharedValue(0);
  const running = working && !reduced && !paused && visible;
  const { value: slowTurn } = useLoop(orbiting && visible, 7000, { to: 360 });
  useEffect(() => {
    if (!running) return;
    // A inversão do ciclo usa o valor de partida; retomar no pico apagaria a respiração.
    pulse.value = 0;
    pulse.value = withRepeat(withTiming(1, { duration: 800, easing: Easing.inOut(Easing.quad) }), -1, true);
    turn.value = withRepeat(withTiming(turn.value + 360, { duration: 1400, easing: Easing.linear }), -1, false);
    return () => {
      cancelAnimation(pulse);
      cancelAnimation(turn);
    };
  }, [running, pulse, turn]);
  const glow = useAnimatedStyle(() => ({
    opacity: reduced ? 0.2 : 0.12 + pulse.value * 0.2,
    transform: [{ scale: reduced ? 1 : 0.9 + pulse.value * 0.18 }],
  }));
  const orbit = useAnimatedStyle(() => ({ transform: [{ rotate: `${reduced ? 0 : turn.value}deg` }] }));
  const slowOrbit = useAnimatedStyle(() => ({ transform: [{ rotate: `${slowTurn.value}deg` }] }));
  const dashR = size / 2 - 1.75;
  // Nove traços na volta, como no desenho aprovado, em qualquer tamanho de marca.
  const dashStep = (dashR * 2 * Math.PI) / 9;
  return (
    <View ref={screenRef} onLayout={onScreenLayout} collapsable={false} testID="session-avatar" style={[styles.avatar, { width: size, height: size }]} pointerEvents="none"
      accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      {/* No iOS, cada opacidade nova refaz a sombra da própria view: a sombra fica numa parada, dentro da que anima. */}
      {working ? <Animated.View style={[styles.glow, glow]}>
        <View testID="session-avatar-glow" style={[styles.glowFill, { borderRadius: size / 2, backgroundColor: accent, boxShadow: `0px 0px 10px ${accent}` }]} />
      </Animated.View> : null}
      {orbiting ? <Animated.View testID="session-avatar-subagents-ring" style={[styles.orbit, slowOrbit]}>
        <Svg width={size} height={size}>
          <Circle cx={size / 2} cy={size / 2} r={dashR} fill="none" stroke={accent} strokeWidth={1.5}
            strokeDasharray={[dashStep * 0.54, dashStep * 0.46]} strokeLinecap="round" />
        </Svg>
      </Animated.View>
        : <View testID="session-avatar-ring" style={[styles.ring, { borderRadius: size / 2, borderColor: waiting ? theme.tokens.status.waiting : limitedBadge ? theme.tokens.status.warning : working && reduced ? accent : theme.tokens.border.default }]} />}
      {/* O arco cobre a borda (inset 1, 1.5 de largura), começando no topo. */}
      {ctxPct !== null ? <View testID="session-avatar-context" style={styles.context}>
        <ContextRing pct={ctxPct} size={size} stroke={2} compact={sessionCompactPct(session)} />
      </View> : null}
      {working ? <Animated.View style={[styles.orbit, orbit]}>
        <View testID="session-avatar-dot" style={[styles.dot, { left: (size - 5) / 2, backgroundColor: accent }]} />
      </Animated.View> : null}
      {known ? <ProviderGlyph provider={glyph} size={size * 20 / 36} inline color={glyph === 'codex' ? theme.tokens.text.primary : undefined} />
        : <HangarMark size={size * 20 / 36} color={theme.tokens.text.secondary} />}
      {/* Quem espera a pessoa vem antes de quem trabalha por ela: o canto é um só. */}
      {waiting ? <View testID="session-avatar-badge" style={[styles.badge, size >= RING_MIN_SIZE && styles.badgeWaiting, { backgroundColor: theme.tokens.status.waiting, borderColor: theme.tokens.bg.base }]}>
        <Icon name="MessageCircle" size={9} color={theme.tokens.bg.base} filled />
      </View> : helper && !limitedBadge ? <View testID="session-avatar-subagents"
        style={[styles.badge, helper === 'bot' ? { backgroundColor: accent } : { backgroundColor: theme.tokens.bg.base, borderWidth: 1, borderColor: accent }]}>
        {helper === 'bot' ? <BotMark size={10} color={theme.tokens.bg.base} />
          : <ProviderGlyph provider={helper} size={9} inline color={helper === 'codex' ? theme.tokens.text.primary : undefined} />}
      </View> : ready ? <View testID="session-avatar-badge" style={[styles.badge, { backgroundColor: limited ? theme.tokens.status.warning : theme.tokens.status.success }]}>
        <Icon name={limited ? 'Hourglass' : 'Check'} size={10} color={theme.tokens.bg.base} />
      </View> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  avatar: { width: 36, height: 36, alignItems: 'center', justifyContent: 'center' },
  ring: { position: 'absolute', inset: 1, borderWidth: 1.5, borderRadius: theme.base.radius.full },
  glow: { position: 'absolute', inset: 3 },
  glowFill: { position: 'absolute', inset: 0 },
  orbit: { position: 'absolute', inset: 0 },
  context: { position: 'absolute', top: 0, left: 0 },
  dot: { position: 'absolute', top: -0.75, left: 15.5, width: 5, height: 5, borderRadius: theme.base.radius.full },
  badge: { position: 'absolute', right: -1, bottom: -1, width: 14, height: 14, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  // A borda na cor do fundo separa o selo do anel, que tem a mesma cor.
  badgeWaiting: { right: -2.5, bottom: -2.5, width: 17, height: 17, borderWidth: 1.5 },
}));
