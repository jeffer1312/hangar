import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, SlideInDown, SlideOutDown, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { IntegrationPreset, IntegrationView } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useSettingsColors } from '../config/colors';
import { InfoNotice } from '../config/InfoNotice';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { MachineSheetHeading } from '../machines/parts';
import { CatalogPresetRow, ConfiguredIntegrationRow } from '../integrations/IntegrationRows';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `google-um-clique`: o toque no Gmail do catálogo, a folha só com Conectar e o aviso do Google, e a
// integração já conectada na lista, com o e-mail da conta. Mesmo ritmo do `slack-um-clique`.
const CYCLE = 6.4;
const TAP = 1;
const SHEET = 1.4;
const CONNECT = 2.8;
const DONE = 3.4;
const STEPS = [TAP, SHEET, CONNECT, DONE];
// Parada: a conta conectada, que é o que a novidade promete.
const STILL = 4.5;
const noop = () => {};

const GMAIL: IntegrationPreset = {
  id: 'google-gmail-app',
  name: m.news_demo_gmail(),
  category: 'productivity',
  description: m.news_google_app_description(),
  url: 'https://gmailmcp.googleapis.com/mcp/v1self',
  url_editable: false,
  auth_kind: 'oauth_hangar_app',
  default_scopes: [],
  requires_loopback_redirect: true,
  brand: { icon: 'gmail', color: '#EA4335' },
};

const CONNECTED: IntegrationView = {
  id: 'google-gmail-app',
  name: m.news_demo_gmail(),
  preset: 'google-gmail-app',
  enabled: true,
  transport: { kind: 'remote_http', url: 'https://gmailmcp.googleapis.com/mcp/v1self', header_names: [] },
  auth: { kind: 'oauth_hangar_app' },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 0,
  updated_at: 0,
  status: 'ready',
  brand: { icon: 'gmail', color: '#EA4335' },
  account_label: m.news_demo_gmail_account(),
};

/** Linha tocada, folha aberta, Conectar apertado e conta conectada no instante `t`. */
export function frameAt(t: number) {
  return { tapped: t >= TAP && t < SHEET, sheet: t >= SHEET && t < DONE, pressed: t >= CONNECT && t < DONE, done: t >= DONE };
}

export function GoogleAppAnimation({ width }: { width: number }) {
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

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width }]}
    >
      {frame.done ? (
        <Animated.View entering={still ? undefined : FadeIn.duration(240)} exiting={still ? undefined : FadeOut.duration(160)} style={styles.list}>
          <MachineHelp>{m.integrations_configured_heading()}</MachineHelp>
          <MachineGroup>
            <ConfiguredIntegrationRow integration={CONNECTED} onPress={noop} />
          </MachineGroup>
        </Animated.View>
      ) : (
        <View style={styles.list}>
          <MachineHelp>{m.integrations_catalog_heading()}</MachineHelp>
          <MachineGroup>
            <Animated.View style={frame.tapped && { backgroundColor: c.hover }}>
              <CatalogPresetRow preset={GMAIL} connectedCount={0} onPress={noop} />
            </Animated.View>
          </MachineGroup>
        </View>
      )}
      {/* A folha sobe por cima do catálogo como na tela: só o aviso do Google e o Conectar. */}
      {frame.sheet ? (
        <Animated.View
          entering={still ? undefined : SlideInDown.duration(280)}
          exiting={still ? undefined : SlideOutDown.duration(240)}
          style={[styles.sheet, { backgroundColor: `rgba(${theme.tokens.glass.panelRgb.join(',')},0.97)`, borderColor: c.border }]}
        >
          <MachineSheetHeading title={GMAIL.name} onClose={noop} />
          <InfoNotice text={m.integrations_google_app_warning()} />
          <MachineGroup>
            <View style={frame.pressed && { backgroundColor: c.hover }}>
              <MachineRow title={m.integrations_connect()} action onPress={noop} />
            </View>
            <MachineRow title={m.integrations_cancel()} onPress={noop} />
          </MachineGroup>
        </Animated.View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura reservada para a folha aberta (o aviso do Google é longo): o cartão não pula entre os passos.
  stage: {
    minHeight: 380, padding: theme.base.space[3], gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  list: { gap: theme.base.space[2] },
  sheet: {
    position: 'absolute', left: 0, right: 0, bottom: 0, top: theme.base.space[8], gap: theme.base.space[2], padding: theme.base.space[3],
    borderTopLeftRadius: theme.base.radius.lg, borderTopRightRadius: theme.base.radius.lg, borderWidth: 1,
  },
}));
