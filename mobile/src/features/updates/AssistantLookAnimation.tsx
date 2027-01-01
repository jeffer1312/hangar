import { useState, type ReactNode } from 'react';
import { View } from 'react-native';
import Animated, { useAnimatedStyle, withTiming } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { ASSISTANT_LOOK_ACCENTS } from '@hangar/core';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { EASE_OUT, PiecePalette } from '../assistant/AssistantPageParts';
import { Balloon, PieceCard, PlainRow } from '../assistant/BoardParts';
import { useLookPalette } from '../assistant/lookPalette';
import { PIECE_GAP } from '../assistant/pieceDrag';
import { VoiceOrb } from '../voice/VoiceOrb';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `assistente-do-seu-jeito-celular`: a tela na cor de fábrica, a cor troca em tudo, e "Para abrir" passa à frente.
const CYCLE = 6.5;
const COLOR = 1.6;
const MOVE = 3.4;
const STEPS = [COLOR, MOVE];
// Movimento reduzido: o desfecho, com a cor e a ordem novas.
const STILL = 5;
const MOVE_MS = 320;
const noop = () => {};

function Place({ shift, still, onHeight, children }: { shift: number; still: boolean; onHeight: (height: number) => void; children: ReactNode }) {
  const style = useAnimatedStyle(() => ({ transform: [{ translateY: withTiming(shift, { duration: still ? 0 : MOVE_MS, easing: EASE_OUT }) }] }), [shift, still]);
  return <Animated.View style={style} onLayout={(e) => onHeight(e.nativeEvent.layout.height)}>{children}</Animated.View>;
}

export function AssistantLookAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const accent = ASSISTANT_LOOK_ACCENTS[t >= COLOR ? 2 : 0];
  const palette = useLookPalette({ accent, surface: 'auto' });
  const [first, setFirst] = useState(0);
  const [second, setSecond] = useState(0);
  const moved = t >= MOVE;
  const piece = (id: string, title: string, row: ReactNode) => <PieceCard piece={{ id, title, rows: [row], ready: true, error: '', onRetry: noop, empty: '' }} />;
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <PiecePalette.Provider value={palette}>
      <View style={styles.hero}>
        <WorkingMarkPaused.Provider value={still}><VoiceOrb form="idle" radius={32} accent={accent} /></WorkingMarkPaused.Provider>
        <View style={styles.balloon}><Balloon text={m.assistant_board_waits_one()} /></View>
      </View>
      <View style={styles.pieces}>
        <Place shift={moved ? second + PIECE_GAP : 0} still={still} onHeight={setFirst}>
          {piece('needs_you', m.assistant_board_needs_you(), <PlainRow key="ask" first title={m.news_linked_sample_parent()} body={m.news_assistant_look_question()} action={m.assistant_board_open()} onPress={noop} />)}
        </Place>
        <Place shift={moved ? -(first + PIECE_GAP) : 0} still={still} onHeight={setSecond}>
          {piece('to_open', m.assistant_board_to_open(), <PlainRow key="page" first title={m.news_assistant_look_page()} body="" action={m.assistant_board_open()} onPress={noop} />)}
        </Place>
      </View>
    </PiecePalette.Provider>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    gap: theme.base.space[3], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  hero: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4], paddingHorizontal: theme.base.space[2] },
  balloon: { flex: 1, minWidth: 0 },
  pieces: { gap: PIECE_GAP },
}));
