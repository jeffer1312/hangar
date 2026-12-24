import { View } from 'react-native';
import { sessionContextPct, shownState, type AggSession, type State } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { StateDot } from '../../ui/StateDot';
import { useSessionSubagents } from '../../stores/openSubagents';
import { SessionAvatar } from '../sessions/SessionAvatar';
import { TRAY_MARK, TrayHeader } from './ActionTray';

const WORD: Record<State, () => string> = {
  working: m.home_sessions_working,
  awaiting_input: m.home_sessions_awaiting,
  idle: m.board_pronto,
  dead: m.native_dead,
};

/** De quem é o menu: a marca da sessão, o nome, o estado e a máquina, como estão agora. */
export function SessionTrayHeader({ session }: { session: AggSession }) {
  const { shown } = useSessionSubagents(session);
  const state = shownState(session);
  return <TrayHeader name={session.name}
    mark={<SessionAvatar session={shown} size={TRAY_MARK} ctxPct={sessionContextPct(session)} />}
    dot={<View accessibilityElementsHidden importantForAccessibility="no-hide-descendants"><StateDot state={state} size={6} /></View>}
    detail={[WORD[state](), session.serverLabel].filter(Boolean).join(' · ')} />;
}
