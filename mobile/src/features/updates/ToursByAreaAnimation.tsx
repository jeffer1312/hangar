import { useContext } from 'react';
import { View } from 'react-native';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { TourBalloon, tourText } from '../tour/TourBalloon';
import { ToursList, tourEntries } from '../tour/ToursSheet';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';
import { WorkingMarkPaused } from '../../ui/WorkingMark';

// Roteiro do `tours-por-area`: o balão "Novo no tour" aponta o ⋯ da lista, depois a folha Tours abre.
const SHEET_AT = 2.8;
const CYCLE = 6;
const STEPS = [SHEET_AT];
const WIDTH = 390;
const HEIGHT = 360;
const noop = () => {};

export function ToursByAreaAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const still = reduced || paused;
  // Parada, fica a folha: é ela que diz o que mudou.
  const t = useScriptStep(STEPS, CYCLE, SHEET_AT, still);
  const sheet = t >= SHEET_AT;
  const { title, body } = tourText('tours');
  const scale = width / WIDTH;
  return <View style={[styles.stage, { width, height: HEIGHT * scale }]} pointerEvents="none"
    accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <View style={[styles.surface, { width: WIDTH, height: HEIGHT, transform: [{ scale }] }]}>
      <View style={styles.bar}>
        <View style={[styles.more, !sheet && { borderColor: theme.tokens.accent.base }]}>
          <Icon name="Ellipsis" size={20} color={theme.tokens.text.secondary} />
        </View>
      </View>
      {sheet
        ? <Animated.View key="sheet" entering={still ? undefined : FadeIn.duration(220)} style={styles.sheet}>
          <ToursList entries={tourEntries(3, 'sessions', true, true)} tipsOn onOpen={noop} onTips={noop} />
        </Animated.View>
        : <Animated.View key="balloon" entering={still ? undefined : FadeIn.duration(200)} style={styles.balloon}>
          <TourBalloon fresh tag={m.native_tour_new_tag()} title={title} body={body} arrow="up" arrowX={330}
            actions={[{ label: m.native_tour_tip_ok(), primary: true, onPress: noop }]} />
        </Animated.View>}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: { overflow: 'hidden', borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default },
  surface: { transformOrigin: 'top left', padding: theme.base.space[3], gap: theme.base.space[3], backgroundColor: superficie(theme, 0.95) },
  bar: { flexDirection: 'row', justifyContent: 'flex-end' },
  more: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.md, borderWidth: 2, borderColor: 'transparent' },
  balloon: { marginTop: theme.base.space[1] },
  sheet: { gap: theme.base.space[3] },
}));
