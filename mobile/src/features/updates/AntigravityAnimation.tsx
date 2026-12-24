import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { CREATE_SESSION_PROVIDERS, providerName, type Provider } from '@hangar/core';
import { ComposerActions, ComposerBox } from '../../chat/ComposerField';
import { SessionSettingsControl } from '../../chat/SessionSettings';
import { SessionSettingsLink } from '../../chat/SessionSettingsFrame';
import { ProviderPicker } from '../create/ProviderPicker';
import { permissionLabel } from '../pills/permissionLabel';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import type { IconName } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `antigravity` e do `opencode`: o agente novo é escolhido entre os outros, a sessão abre com o modelo
// dele na pílula, em Plano, e o modo troca.
const PICK = 1.4;
const SESSION = 2.8;
const SWITCH = 4.4;
const CYCLE = 6;
const STEPS = [PICK, SESSION, SWITCH];
// Movimento reduzido: o agente novo já na sessão, com o modelo e o modo trocado.
const STILL = 5;
// Largura de telefone, reduzida ao cartão: o chip do composer tem o espaço que tem no chat e mostra o modelo inteiro.
const WIDTH = 420;
// Os mesmos ícones que o chip do composer usa para cada modo.
const MODE_ICON = { plan: 'Diamond', auto: 'Sparkles', acceptEdits: 'Pencil' } satisfies Record<string, IconName>;
type Mode = keyof typeof MODE_ICON;
type Newcomer = { provider: Provider; model: string; mode: Mode };
const ANTIGRAVITY: Newcomer = { provider: 'antigravity', model: 'Gemini 4 Neon (Low)', mode: 'auto' };
export const OPENCODE: Newcomer = { provider: 'opencode', model: 'GPT-6.2 Sol', mode: 'acceptEdits' };
const noop = () => {};
const none = async () => {};

export type ArrivalFrame = { provider: Provider; session: boolean; mode: Mode };

export function frameAt(t: number, agent: Newcomer = ANTIGRAVITY): ArrivalFrame {
  return {
    provider: t < PICK ? 'claude' : agent.provider,
    session: t >= SESSION,
    mode: t >= SWITCH ? agent.mode : 'plan',
  };
}

export const AntigravityAnimation = ({ width }: { width: number }) => <ArrivalAnimation width={width} agent={ANTIGRAVITY} />;
export const OpenCodeAnimation = ({ width }: { width: number }) => <ArrivalAnimation width={width} agent={OPENCODE} />;

function ArrivalAnimation({ width, agent }: { width: number; agent: Newcomer }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [innerHeight, setInnerHeight] = useState(0);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const { provider, session, mode } = frameAt(t, agent);
  const enter = still ? undefined : FadeIn.duration(200);
  const plan = session && mode === 'plan';
  const scale = width / WIDTH;
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width, height: innerHeight ? innerHeight * scale : undefined }]}>
      {/* A escala não muda a medida do layout: o cartão recebe a altura medida já reduzida. */}
      <View onLayout={(e) => setInnerHeight(e.nativeEvent.layout.height)} style={[styles.surface, { width: WIDTH, transform: [{ scale }] }]}>
        {/* O seletor continua montado e dá a altura; na sessão o modo ocupa o lugar dele e o cartão não pula. */}
        <View>
          <View style={session ? styles.hidden : undefined}>
            <ProviderPicker value={provider} onChange={noop} providers={CREATE_SESSION_PROVIDERS} />
          </View>
          {session ? (
            <Animated.View key={`mode-${mode}`} entering={enter} style={styles.over}>
              <SessionSettingsLink label={m.native_ctl_mode_title()} value={permissionLabel(mode)} onPress={noop} />
            </Animated.View>
          ) : null}
        </View>
        <ComposerBox focused={false} footer={(
          <ComposerActions attach={{ onPress: noop, disabled: false }}
            mic={{ onPress: noop, disabled: false, recording: false, styleLabel: '', onStyle: noop }}
            send={{ label: m.nova_conversa_enviar(), disabled: true, onPress: noop }}
            settings={(
              <Animated.View key={session ? `session-${mode}` : `create-${provider}`} entering={enter} style={styles.chip}>
                {/* Na criação o chip é só o logo do agente; na sessão, o modelo e o modo. Miniatura só leitura: sem painel. */}
                <SessionSettingsControl open={false} onOpen={noop} onClose={noop} panel={false}
                  glyph={session ? undefined : <ProviderGlyph provider={provider} size={16} inline />}
                  plan={plan} icon={session ? MODE_ICON[mode] : undefined} modeText={session ? permissionLabel(mode) : null}
                  model={{ display: agent.model, items: [], select: none }}
                  effort={{ hidden: true, items: [], select: none }}
                  fast={{ hidden: true, tier: 'default', available: false, choose: none }} />
              </Animated.View>
            )} />
        )}>
          <Text style={styles.placeholder} numberOfLines={1}>{m.composer_mensagem_para({ nome: providerName(provider) })}</Text>
        </ComposerBox>
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  surface: { transformOrigin: 'top left', gap: theme.base.space[2], padding: theme.base.space[3] },
  hidden: { opacity: 0 },
  over: { position: 'absolute', top: 0, bottom: 0, left: 0, right: 0, justifyContent: 'center' },
  chip: { flexShrink: 1, minWidth: 0 },
  placeholder: { padding: theme.base.space[3], fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
}));
