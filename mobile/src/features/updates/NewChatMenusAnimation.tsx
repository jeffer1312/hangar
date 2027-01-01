import { useState, type ReactNode } from 'react';
import { View } from 'react-native';
import Animated, { useAnimatedStyle } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { ChoiceTitle } from '../create/ChoiceParts';
import { FolderStage, HEIGHT, WhereStage, type PathStop } from '../create/ChoiceStage';
import { OUT, useTo } from '../mainMachine/Stage';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `menus-da-conversa-nova`, nos palcos dos próprios menus: a cópia nova nasce ao lado da sua pasta, com a branch de onde
// parte no arco, e depois o caminho cresce a cada pasta aberta.
const COPY = 4.4;
const CYCLE = COPY + 4;
const FADE = 0.3;
const CHOSEN = 1.2;
const OPENS = [COPY + 1.1, COPY + 2.2];
const STEPS = [CHOSEN, COPY - FADE, COPY, ...OPENS, CYCLE - FADE];
// Movimento reduzido: a cópia já escolhida.
const STILL = CHOSEN;
/** Abaixo desta largura os arcos do caminho não têm espaço: o palco encolhe inteiro. */
const FULL = 360;

const noop = () => {};

/** O palco, quantas pastas já abriram e se ele está saindo, no instante `t` do roteiro. */
export function frameAt(t: number): { scene: 'copy' | 'folder'; copied: boolean; opened: number; leaving: boolean } {
  const scene = t < COPY ? 'copy' : 'folder';
  return { scene, copied: t >= CHOSEN, opened: OPENS.filter((at) => t >= at).length, leaving: t >= (scene === 'copy' ? COPY : CYCLE) - FADE };
}

/** O caminho de exemplo. Sem `back`: aqui nenhum quadrado se toca. */
const samplePath = (): PathStop[] => [
  { key: 'machine', name: m.news_rows_sample_machine(), icon: 'Laptop' },
  { key: 'root', name: m.mobile_memory_projects(), icon: 'Folder' },
  { key: 'clients', name: m.new_chat_news_sample_clients(), icon: 'Folder' },
  { key: 'store', name: m.new_chat_news_sample_store(), icon: 'GitBranch' },
];

export function NewChatMenusAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  // Cada volta do roteiro monta outro palco, para a entrada tocar de novo.
  const [turn, setTurn] = useState({ t, round: 0 });
  if (turn.t !== t) setTurn({ t, round: turn.round + (t < turn.t ? 1 : 0) });
  const { scene, copied, opened, leaving } = frameAt(t);
  const inner = width - 2;
  const full = Math.max(inner, FULL);
  const scale = inner / full;
  const path = samplePath();
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.card, { width }]}>
    <WorkingMarkPaused.Provider value={still}>
      <Scene key={`${scene}-${turn.round}`} leaving={leaving}>
        <View style={{ height: HEIGHT * scale }}>
          <View style={[styles.stage, { width: full, transform: [{ scale }] }]}>
            {scene === 'copy' ? <WhereStage provider="claude" place={copied ? 'copy' : 'here'} from="here" copyName={m.new_chat_where_node_copy()} base={copied ? m.news_branch_sample_main() : ''} />
              : <FolderStage stops={path.slice(0, path.length - OPENS.length + opened)} onBack={noop} />}
          </View>
        </View>
        <View style={styles.texts}>
          {scene === 'copy' ? <ChoiceTitle title={m.worktree_menu_titulo()} body={copied ? m.new_chat_where_copy_body() : m.new_chat_where_here_body()} />
            : <ChoiceTitle title={m.new_chat_folder_title()} body={m.new_chat_folder_body()} />}
        </View>
      </Scene>
    </WorkingMarkPaused.Provider>
  </View>;
}

function Scene({ leaving, children }: { leaving: boolean; children: ReactNode }) {
  const shown = useTo(leaving ? 0 : 1, FADE * 1000, 0, OUT);
  const fade = useAnimatedStyle(() => ({ opacity: shown.value }));
  return <Animated.View style={fade}>{children}</Animated.View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  stage: { position: 'absolute', top: 0, left: 0, transformOrigin: 'top left' },
  // Espaço para a frase em duas linhas: o cartão não pula quando ela troca.
  texts: { minHeight: 88 },
}));
