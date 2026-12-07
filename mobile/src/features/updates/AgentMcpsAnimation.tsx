import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, SlideInDown, SlideOutDown, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { agentMcpEditorDraft, formatCommandArgs, type AgentMcpServer } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useSettingsColors } from '../config/colors';
import { MachineField, MachineGroup, MachineHelp } from '../machines/MachineRows';
import { MachineSheetHeading } from '../machines/parts';
import { FoundAgentServerRow, ImportedValueField } from '../integrations/FoundAgentPieces';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `mcps-dos-agentes`: a lista "Encontradas nos seus agentes", o toque em Adicionar no rea e o
// formulário já preenchido, com a chave do agente vazia pedindo para digitar de novo.
const CYCLE = 6.4;
const TAP = 1.2;
const FORM = 1.6;
const CLOSE = 5.6;
const STEPS = [TAP, FORM, CLOSE];
// Parada: o formulário aberto com o campo da chave vazio e avisado.
const STILL = 3;
const noop = () => {};

const REA: AgentMcpServer = {
  name: 'rea',
  suggested_id: 'rea',
  transport: {
    kind: 'local_stdio',
    command: ['node', 'server.js'],
    env: [{ name: 'REA_TOKEN', value: '', to_enter: true }],
  },
  dropped: [],
  sources: [
    { agent: 'claude', account: 'default', file: '~/.claude.json' },
    { agent: 'codex', account: 'default', file: '~/.codex/config.toml' },
  ],
};

const OTHERS: AgentMcpServer[] = [
  {
    name: 'context7',
    suggested_id: 'context7',
    transport: { kind: 'local_stdio', command: ['npx', '-y', '@upstash/context7-mcp'], env: [] },
    dropped: [],
    sources: [{ agent: 'pi', account: 'default', file: '~/.pi/agent/mcp.json' }],
  },
  {
    name: 'github',
    suggested_id: 'github',
    transport: { kind: 'remote_http', url: 'https://api.githubcopilot.com/mcp/', headers: [], oauth: false },
    dropped: [],
    sources: [{ agent: 'kimi', account: 'default', file: '~/.kimi/mcp.json' }],
  },
  {
    name: 'cloudflare',
    suggested_id: 'cloudflare',
    transport: { kind: 'remote_http', url: 'https://bindings.mcp.cloudflare.com/mcp', headers: [], oauth: true },
    dropped: [],
    sources: [{ agent: 'antigravity', account: 'default', file: '~/.gemini/antigravity/mcp_config.json' }],
    added_as: 'cloudflare',
  },
];

/** Linha do rea tocada e formulário aberto no instante `t`. */
export function frameAt(t: number) {
  return { tapped: t >= TAP && t < FORM, form: t >= FORM && t < CLOSE };
}

export function AgentMcpsAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const frame = frameAt(t);
  // O formulário sai da mesma função que preenche a folha de verdade.
  const [draft] = useState(() => agentMcpEditorDraft(REA));

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width }]}
    >
      <MachineHelp>{m.integrations_found_heading()}</MachineHelp>
      <MachineGroup>
        <Animated.View style={frame.tapped && { backgroundColor: c.hover }}>
          <FoundAgentServerRow server={REA} onAdd={noop} />
        </Animated.View>
        {OTHERS.map((server) => <FoundAgentServerRow key={server.suggested_id} server={server} onAdd={noop} />)}
      </MachineGroup>
      {/* O formulário sobe por cima da lista como a folha sobe na tela. */}
      {frame.form && draft ? (
        <Animated.View
          entering={still ? undefined : SlideInDown.duration(280)}
          exiting={still ? undefined : SlideOutDown.duration(240)}
          style={[styles.sheet, { backgroundColor: `rgba(${theme.tokens.glass.panelRgb.join(',')},0.97)`, borderColor: c.border }]}
        >
          <MachineSheetHeading title={m.integrations_found_add()} onClose={noop} />
          <MachineHelp>{draft.from}</MachineHelp>
          <MachineGroup>
            <MachineField label={m.integrations_field_command()} value={formatCommandArgs(draft.command)} editable={false} stacked multiline />
          </MachineGroup>
          <Animated.View entering={still ? undefined : FadeIn.delay(320).duration(220)} exiting={still ? undefined : FadeOut.duration(120)} style={styles.values}>
            <MachineHelp>{m.integrations_found_env_heading()}</MachineHelp>
            <MachineGroup>
              {draft.values.map((entry) => <ImportedValueField key={entry.name} entry={entry} disabled onChangeText={noop} />)}
            </MachineGroup>
          </Animated.View>
        </Animated.View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura reservada para o formulário aberto: o cartão não pula entre os passos.
  stage: {
    minHeight: 400, padding: theme.base.space[3], gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  sheet: {
    position: 'absolute', left: 0, right: 0, bottom: 0, top: theme.base.space[8], gap: theme.base.space[2], padding: theme.base.space[3],
    borderTopLeftRadius: theme.base.radius.lg, borderTopRightRadius: theme.base.radius.lg, borderWidth: 1,
  },
  values: { gap: theme.base.space[2] },
}));
