import { useEffect, useRef, useState } from 'react';
import { Text, View } from 'react-native';
import { useSharedValue } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { outsideSessionLine, type OutsideAppKind, type OutsideSession } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { HangarMark } from '../../ui/HangarMark';
import { Icon } from '../../ui/Icon';
import { splitSessionRef } from '../assistant/suggestion';
import { useSettingsColors } from '../config/colors';
import { DECIDE_HEIGHT, DecideStage, TRIP_MS, type DecideCargo } from '../mainMachine/Stage';
import { AppLogo } from './AppLogo';
import { sessionTone } from './model';

const ASK: readonly DecideCargo[] = [{ icon: 'MessageCircle', from: 'app' }];
const ANSWER: readonly DecideCargo[] = [{ icon: 'Check', from: 'session' }];

/** O caminho do pedido: App, Hangar e sessão. O pacote só viaja com a sessão trabalhando; quando a resposta chega ao app, volta uma vez. */
export function AppPath({ kind, name, session, live }: { kind: OutsideAppKind; name: string; session: OutsideSession | undefined; live: boolean }) {
  const { theme } = useUnistyles();
  const shrink = useSharedValue(1);
  const [width, setWidth] = useState(0);
  const working = session?.state === 'working';
  const delivered = session?.state === 'done' && session.delivered;
  const [answering, setAnswering] = useState(false);
  const was = useRef(delivered);
  useEffect(() => {
    const arrived = delivered && !was.current;
    was.current = delivered;
    if (!arrived) { setAnswering(false); return; }
    setAnswering(true);
    const timer = setTimeout(() => setAnswering(false), TRIP_MS);
    return () => clearTimeout(timer);
  }, [delivered]);
  return <View style={styles.path} onLayout={(event) => setWidth(event.nativeEvent.layout.width)}>
    {width ? <DecideStage key={answering ? 'answer' : 'ask'} width={width} shrink={shrink} idle={!session} moving={live && (working || answering)} cargo={answering ? ANSWER : ASK}
      main={{ id: 'hangar', name: m.native_brand(), icon: 'AppWindow', face: <HangarMark size={27} color={theme.ink.onAction} />, badge: null }}
      others={[
        { id: 'app', name, icon: 'Plus', face: kind === 'other' ? undefined : <AppLogo kind={kind} size={36} />, badge: delivered && !answering ? 'ok' : null },
        { id: 'session', name: m.outside_apps_session(), icon: 'Terminal', badge: session?.state === 'done' ? 'ok' : session?.state === 'asking' ? 'warn' : null },
      ]} /> : null}
  </View>;
}

/** A sessão mais nova que o app abriu e como ela está. */
export function SessionItem({ name, session }: { name: string; session: OutsideSession | undefined }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const tone = sessionTone(session);
  const color = tone === 'working' ? c.accentText : tone === 'waiting' ? theme.tokens.status.waiting : tone === 'done' ? theme.tokens.status.success : c.muted;
  return <View accessible style={[styles.item, { borderColor: c.border, backgroundColor: theme.tokens.fillSubtle }, !session && styles.faded]}>
    <View style={[styles.square, { backgroundColor: c.accentDim }]}><Icon name="Terminal" size={20} color={c.accentText} /></View>
    <View style={styles.texts}>
      <Text numberOfLines={2} style={[styles.name, { color: c.text }]}>{session ? splitSessionRef(session.session).name : m.outside_apps_session()}</Text>
      <Text style={[styles.small, { color }]}>{outsideSessionLine(name, session)}</Text>
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  path: { height: DECIDE_HEIGHT },
  item: { minHeight: 68, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  faded: { opacity: 0.6 },
  square: { width: 40, height: 40, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
}));
