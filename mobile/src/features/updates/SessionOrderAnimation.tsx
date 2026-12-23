import { useMemo } from 'react';
import { View } from 'react-native';
import Animated, { FadeOut, LinearTransition, ZoomIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { AggSession } from '@hangar/core';
import { SessionRow } from '../sessions/SessionRow';
import { SessionSectionCard } from '../sessions/SessionSection';
import { buildSessionSections } from '../sessions/sessionSections';
import { orderRanks } from '../sessions/manualOrder';
import { Glass } from '../../ui/Glass';
import { SettingsList } from '../../ui/SettingsList';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `ordem-manual`: o toque longo abre o menu da segunda sessão e Mover para baixo a leva um lugar abaixo,
// duas vezes. A que espera você fica onde está, só com a cor.
const CYCLE = 6.5;
const MENU = 0.8;
const PRESS = 1.6;
const MOVE = 2.0;
const MENU2 = 3.2;
const PRESS2 = 4.0;
const MOVE2 = 4.4;
const STEPS = [MENU, PRESS, MOVE, MENU2, PRESS2, MOVE2];
// Movimento reduzido: a sessão já levada um lugar abaixo.
const STILL = 2.5;

const noop = () => {};
const NO_GROUPS = new Set<string>();

function sampleRows(): AggSession[] {
  const base = { serverId: 'news', serverLabel: '', serverColor: '', provider: 'claude' as const, tracked: true, state: 'idle' as const, branch: 'main' };
  const now = Date.now() / 1000;
  return [
    { ...base, name: m.news_tags_sample_session(), last_activity: now - 240 },
    { ...base, name: m.news_rename_sample_name(), last_activity: now - 900 },
    { ...base, name: m.news_tags_sample_session_other(), state: 'awaiting_input', last_activity: now - 1800 },
    { ...base, name: m.news_rename_sample_generic(), last_activity: now - 3 * 3600 },
  ];
}

export function SessionOrderAnimation({ width }: { width: number }) {
  const { theme, rt } = useUnistyles();
  const reduced = useReducedMotion();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced);
  const rows = useMemo(sampleRows, []);
  const target = rows[1].name;
  const steps = (t >= MOVE ? 1 : 0) + (t >= MOVE2 ? 1 : 0);
  const sections = useMemo(() => {
    const keys = rows.map((r) => `${r.serverId}::${r.name}`);
    const [moved] = keys.splice(1, 1);
    keys.splice(1 + steps, 0, moved);
    return buildSessionSections(rows, 'exclude', 'none', '', NO_GROUPS, undefined, [], undefined, undefined, undefined, orderRanks(keys), false);
  }, [rows, steps]);
  const pressed = (t >= PRESS && t < MOVE) || (t >= PRESS2 && t < MOVE2);
  const items = useMemo(() => [
    { id: 'rename', label: m.sessao_renomear() },
    { id: 'up', label: m.mobile_session_move_up() },
    { id: 'down', label: m.mobile_session_move_down(), selected: pressed },
  ], [pressed]);
  const menu = (t >= MENU && t < MOVE) || (t >= MENU2 && t < MOVE2);
  const layout = reduced ? undefined : LinearTransition.duration(320);
  const data = sections.flatMap((s) => s.data);
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {data.map((s, index) => {
      const open = menu && s.name === target;
      return <Animated.View key={s.name} layout={layout} style={open && styles.raised}>
        <View style={open && { backgroundColor: superficie(theme, 0.6) }}>
          <SessionSectionCard index={index} total={data.length}>
            <SessionRow session={s} compact mostrarServidor={false} onPress={noop} />
          </SessionSectionCard>
        </View>
        {open ? <Animated.View entering={reduced ? undefined : ZoomIn.duration(180)} exiting={reduced ? undefined : FadeOut.duration(140)}
          style={[styles.menu, { boxShadow: `0 8px 28px rgba(0,0,0,${rt.themeName === 'dark' ? 0.4 : 0.16})` }]}>
          <View style={[StyleSheet.absoluteFill, styles.menuRadius, { backgroundColor: `rgba(${theme.tokens.glass.panelRgb.join(',')},0.97)` }]} />
          <Glass variant="modal" style={styles.menuPanel}>
            <SettingsList items={items} onPick={noop} searchable={false} />
          </Glass>
        </Animated.View> : null}
      </Animated.View>;
    })}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura com folga para o menu aberto na terceira linha: o cartão não corta o menu nem pula.
  stage: {
    minHeight: 372, padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  raised: { zIndex: 2 },
  menu: { position: 'absolute', top: '100%', right: theme.base.space[3], width: '62%', borderRadius: theme.base.radius.lg },
  menuRadius: { borderRadius: theme.base.radius.lg },
  menuPanel: { borderRadius: theme.base.radius.lg, padding: theme.base.space[1] },
}));
