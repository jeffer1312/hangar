import { useMemo } from 'react';
import { View } from 'react-native';
import Animated, { FadeOut, LinearTransition, ZoomIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { Credencial } from '@hangar/core';
import { AccountRow, type AccountRowData, type AccountRowHandlers } from '../accounts/AccountRow';
import { Glass } from '../../ui/Glass';
import { SettingsList } from '../../ui/SettingsList';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `ordem-das-contas`: o toque longo abre o menu da segunda conta e "Abrir primeiro" a leva ao topo com o número 1.
const CYCLE = 6;
const MENU = 1;
const PRESS = 2;
const MOVE = 2.5;
const STEPS = [MENU, PRESS, MOVE];
// Movimento reduzido: a conta já no topo.
const STILL = 3;

const noop = () => {};
const HANDLERS: AccountRowHandlers = { signIn: noop, remove: noop, editEngine: noop, removeEngine: noop, refreshClaude: async () => {},
  antigravitySignIn: noop, antigravitySignOut: noop, antigravityRemove: noop, antigravityTerms: noop, openCodeOpen: noop, openCodeSignIn: noop, openCodeDisconnect: noop, saveOrder: noop };

function sampleRow(key: string, title: string, pct: number): AccountRowData {
  const credential: Credencial = { id: `claude:${key}`, tipo: 'claude', auth_method: 'oauth', nome: title, nome_natural: title, ativa: false, usos: [],
    cota: { estado: 'lida', janelas: [{ rotulo: '7d', pct }] } };
  return { key, provider: 'claude', title, plan: '', email: '', description: '', active: false, account: null, credential, canSignIn: false };
}

export function AccountOrderAnimation({ width }: { width: number }) {
  const { theme, rt } = useUnistyles();
  const reduced = useReducedMotion();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced);
  const pinned = t >= MOVE;
  const menu = t >= MENU && t < MOVE;
  const rows = useMemo(() => {
    const personal = sampleRow('personal', m.news_account_order_personal(), 62);
    const work = sampleRow('work', m.news_account_order_work(), 4);
    return pinned ? [{ ...work, place: 1 }, personal] : [personal, work];
  }, [pinned]);
  const items = [
    { id: 'first', label: m.native_usage_card_order_first(), selected: t >= PRESS },
    { id: 'up', label: m.mobile_session_move_up() },
    { id: 'down', label: m.mobile_session_move_down() },
  ];
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {rows.map((row) => <Animated.View key={row.key} layout={reduced ? undefined : LinearTransition.duration(320)}>
      <AccountRow row={row} term="" enterIndex={null} server={null} order={null} busy={false} engineReady={false} engineBusy={false} handlers={HANDLERS} />
    </Animated.View>)}
    {menu ? <Animated.View entering={reduced ? undefined : ZoomIn.duration(180)} exiting={reduced ? undefined : FadeOut.duration(140)}
      style={[styles.menu, { boxShadow: `0 8px 28px rgba(0,0,0,${rt.themeName === 'dark' ? 0.4 : 0.16})` }]}>
      <View style={[StyleSheet.absoluteFill, styles.menuRadius, { backgroundColor: `rgba(${theme.tokens.glass.panelRgb.join(',')},0.97)` }]} />
      <Glass variant="modal" style={styles.menuPanel}>
        <SettingsList items={items} onPick={noop} searchable={false} />
      </Glass>
    </Animated.View> : null}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura com folga para o menu aberto sob a segunda conta: o cartão não corta o menu nem pula.
  stage: {
    minHeight: 372, padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  menu: { position: 'absolute', bottom: theme.base.space[2], right: theme.base.space[3], width: '66%', borderRadius: theme.base.radius.lg },
  menuRadius: { borderRadius: theme.base.radius.lg },
  menuPanel: { borderRadius: theme.base.radius.lg, padding: theme.base.space[1] },
}));
