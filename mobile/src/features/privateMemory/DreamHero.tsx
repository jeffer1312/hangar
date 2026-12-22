import { Text, View } from 'react-native';
import Svg, { Circle, Defs, G, Path, RadialGradient, Rect, Stop } from 'react-native-svg';
import { useIsFocused } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { dreamSince, startDream, type DreamConfig, type DreamProgress, type DreamStatus } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { useNow } from '../../ui/useNow';
import { Tap, usePalette } from '../assistant/AssistantPageParts';
import type { Dream } from '../dream/useDream';
import { ARC_START, arcPoint, dreamHero, heroFraction, type DreamHeroState } from './dreamHeroModel';
import { Meter } from './pageParts';

const MOON = 'M20 14.5A8.5 8.5 0 1 1 9.5 4a6.8 6.8 0 0 0 10.5 10.5z';

function texts(hero: DreamHeroState): { title: string; text: string; problem?: string } {
  switch (hero.kind) {
    case 'none': return { title: m.mobile_memory_hero_none(), text: m.mobile_memory_hero_none_hint() };
    case 'idle': return {
      title: !hero.hour ? m.mobile_memory_hero_manual() : hero.hour.startsWith('01:') ? m.mobile_memory_hero_at_one({ time: hero.hour })
        : m.mobile_memory_hero_at({ time: hero.hour }),
      text: !hero.on ? m.dream_user_memory() : hero.on === 1 ? m.mobile_memory_hero_on_one() : m.mobile_memory_hero_on_many({ n: hero.on }),
      problem: hero.problem,
    };
    case 'running': return { title: m.mobile_memory_hero_running(), text: hero.text };
    case 'done': return {
      title: m.mobile_memory_hero_done(), problem: hero.problem,
      text: !hero.projects ? m.mobile_memory_hero_done_none() : hero.projects === 1 ? m.mobile_memory_hero_done_one({ cost: hero.cost })
        : m.mobile_memory_hero_done_many({ n: hero.projects, cost: hero.cost }),
    };
    case 'stopped': return { title: m.mobile_memory_hero_stopped(), text: m.mobile_memory_hero_stopped_hint(), problem: hero.problem };
    case 'error': return { title: m.dream_progress_failed(), text: '', problem: hero.reason };
  }
}

/** Topo da aba Sonho: o arco da noite, o que está acontecendo e a ação que cabe agora. */
export function DreamHero({ d, status, config, onPick, onChanges }: {
  d: Dream; status: DreamStatus; config: DreamConfig; onPick: () => void; onChanges: (run: string) => void;
}) {
  const p = usePalette();
  const { dreamer, busy } = d;
  const hero = dreamHero({ status, config, progress: d.progress, finished: d.finished });
  const { title, text, problem } = texts(hero);
  const start = () => { if (dreamer) void d.act(() => startDream(dreamer)); };
  const run = { label: hero.kind === 'error' ? m.dream_progress_retry() : m.dream_run_now(), onPress: start, disabled: busy || !dreamer };
  const action = hero.kind === 'none' ? { label: m.mobile_memory_hero_pick(), onPress: onPick, disabled: false }
    : hero.kind === 'running' ? { label: hero.stopping ? m.dream_progress_stopping() : m.dream_progress_stop(), onPress: d.stop, disabled: busy || hero.stopping }
    : (hero.kind === 'done' || hero.kind === 'stopped') && hero.projects
      ? { label: m.mobile_memory_hero_changes(), onPress: () => onChanges(hero.run), disabled: false } : run;
  const second = action !== run && (hero.kind === 'stopped' || (hero.kind === 'done' && hero.again)) ? run : null;
  const percent = hero.kind === 'running' ? Math.round(hero.fraction * 100) : 0;
  return (
    <View style={styles.hero}>
      <Arc hero={hero} />
      <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{title}</Text>
      {text ? <Text style={[styles.text, { color: p.sub }]}>{text}</Text> : null}
      {problem ? <Text selectable style={[styles.text, { color: p.danger }]} accessibilityRole="alert">{problem}</Text> : null}
      {hero.kind === 'running' ? <>
        <Meter percent={percent} accessibilityRole="progressbar" accessibilityValue={{ min: 0, max: 100, now: percent }} />
        {hero.live ? <RunningFoot stage={hero.stage} live={hero.live} /> : null}
      </> : null}
      <View style={styles.action}>
        <HeroButton {...action} primary={hero.kind !== 'running'} />
        {second ? <HeroButton {...second} /> : null}
      </View>
    </View>
  );
}

function HeroButton({ label, onPress, disabled, primary = false }: { label: string; onPress: () => void; disabled: boolean; primary?: boolean }) {
  const p = usePalette();
  return <Tap label={label} disabled={disabled} onPress={() => { haptic.selection(); onPress(); }}
    style={[styles.button, { backgroundColor: primary ? p.acc : p.s3 }, disabled && styles.disabled]}>
    <Text style={[styles.buttonText, { color: primary ? p.onAcc : p.ink }]}>{label}</Text>
  </Tap>;
}

/** O passo do projeto atual e há quanto tempo a rodada anda: é o que mostra que ela não travou. */
function RunningFoot({ stage, live }: { stage: string; live: DreamProgress }) {
  const p = usePalette();
  const now = useNow(useIsFocused());
  return <Text style={[styles.foot, { color: p.ter }]}>{[stage,
    m.mobile_memory_hero_running_foot({ elapsed: dreamSince(live.started_at, now), idle: dreamSince(live.last_activity_at, now) })].filter(Boolean).join('\n')}</Text>;
}

function Arc({ hero }: { hero: DreamHeroState }) {
  const p = usePalette();
  const dim = hero.kind === 'none';
  const lit = hero.kind === 'running' || hero.kind === 'done';
  const f = heroFraction(hero);
  const { x, y } = arcPoint(f);
  const end = arcPoint(1);
  return (
    <View style={styles.arc} accessible={false} importantForAccessibility="no-hide-descendants">
      <Svg width="100%" height="100%" viewBox="0 0 340 146">
        <Defs>
          <RadialGradient id="dreamGlow" cx="50%" cy="60%" r="50%">
            <Stop offset="0" stopColor={p.acc} stopOpacity={dim ? 0.1 : 0.26} /><Stop offset="1" stopColor={p.acc} stopOpacity={0} />
          </RadialGradient>
        </Defs>
        <Rect width="340" height="146" fill="url(#dreamGlow)" />
        <Path d={`${ARC_START}${end.x} ${end.y}`} fill="none" stroke={p.line2} strokeWidth={5} strokeLinecap="round" />
        {lit && f > 0.01 ? <Path d={`${ARC_START}${x} ${y}`} fill="none" stroke={p.acc} strokeWidth={5} strokeLinecap="round" /> : null}
        <Circle cx={x} cy={y} r={20} fill={p.canvas} stroke={dim ? p.line2 : p.acc} strokeWidth={1.5} />
        <G transform={`translate(${x - 11} ${y - 11}) scale(0.92)`}>
          <Path d={MOON} fill="none" stroke={dim ? p.ter : p.acc2} strokeWidth={1.9} strokeLinejoin="round" />
        </G>
      </Svg>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  hero: { alignItems: 'center', gap: theme.base.space[1.5] },
  arc: { width: '100%', maxWidth: 320, aspectRatio: 340 / 146 },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, letterSpacing: -0.4, textAlign: 'center' },
  text: { fontSize: theme.base.text.sm, lineHeight: 21, textAlign: 'center', maxWidth: 300 },
  foot: { fontSize: theme.base.text.xs, lineHeight: 18, textAlign: 'center' },
  action: { marginTop: theme.base.space[2], flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'center', gap: theme.base.space[2] },
  button: { minHeight: 44, paddingHorizontal: theme.base.space[6], borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  disabled: { opacity: 0.45 },
}));
