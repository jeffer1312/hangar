import { useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { disconnectOutsideApp, outsideApp } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { Sheet } from '../../ui/Sheet';
import { useSettingsColors } from '../config/colors';
import { SectionCard } from '../config/SectionCard';
import { Notice } from '../machines/parts';
import { GhostButton, MainButton } from '../mainMachine/Buttons';
import { AppLogo } from './AppLogo';
import { connectedName } from './model';
import type { StrayApp } from './store';

/** `name` nulo: ainda não se perguntou nada. O texto fica enquanto a folha desce. */
export function DisconnectSheet({ name, open, onClose, onConfirm }: { name: string | null; open: boolean; onClose: () => void; onConfirm: () => void }) {
  const c = useSettingsColors();
  return <Sheet open={open} sizes={['auto']} onDismiss={onClose}>
    {name !== null ? <View style={styles.sheet}>
      <Text accessibilityRole="header" style={[styles.sheetTitle, { color: c.text }]}>{m.outside_apps_disconnect_title({ app: name })}</Text>
      <Text style={[styles.sheetBody, { color: c.muted }]}>{m.outside_apps_disconnect_body()}</Text>
      <View style={styles.sheetActions}>
        <GhostButton label={m.comum_cancelar()} onPress={onClose} />
        <MainButton label={m.outside_apps_disconnect()} look="accent" onPress={onConfirm} />
      </View>
    </View> : null}
  </Sheet>;
}

/** Os que entram por uma máquina que não é mais a principal: daqui só se desconecta. */
export function StrayApps({ strays, onGone }: { strays: readonly StrayApp[]; onGone: (stray: StrayApp) => void }) {
  const c = useSettingsColors();
  const [asked, setAsked] = useState<StrayApp | null>(null);
  const [asking, setAsking] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [error, setError] = useState('');
  const disconnect = async () => {
    if (!asked || leaving) return;
    haptic.selection(); setAsking(false); setError(''); setLeaving(true);
    try {
      await disconnectOutsideApp(asked.server, asked.app.id);
      haptic.success();
      onGone(asked);
    } catch { haptic.error(); setError(m.outside_apps_action_failed()); } finally { setLeaving(false); }
  };
  return <>
    <Notice error text={error} />
    {strays.length ? <SectionCard>
      {strays.map((stray) => {
        const { server, app } = stray;
        const title = m.outside_apps_stray({ app: connectedName(app), machine: server.label });
        return <View key={`${server.id}:${app.id}`} style={[styles.row, { borderTopColor: c.border }]}>
          <AppLogo kind={outsideApp(app.kind).kind} size={32} />
          <View style={styles.texts}>
            <Text style={[styles.name, { color: c.text }]}>{title}</Text>
            <Text style={[styles.small, { color: c.muted }]}>{m.outside_apps_stray_hint({ machine: server.label })}</Text>
            <Pressable accessibilityRole="button" accessibilityLabel={`${m.outside_apps_disconnect()}: ${title}`} accessibilityState={{ disabled: leaving }} disabled={leaving}
              onPress={() => { haptic.selection(); setAsked(stray); setAsking(true); }} style={({ pressed }) => [styles.action, (pressed || leaving) && styles.dim]}>
              <Text style={[styles.name, { color: c.accentText }]}>{m.outside_apps_disconnect()}</Text>
            </Pressable>
          </View>
        </View>;
      })}
    </SectionCard> : null}
    <DisconnectSheet name={asked && connectedName(asked.app)} open={asking} onClose={() => setAsking(false)} onConfirm={() => { void disconnect(); }} />
  </>;
}

const styles = StyleSheet.create((theme) => ({
  sheet: { paddingHorizontal: theme.base.space[5], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[6] },
  sheetTitle: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  sheetBody: { marginTop: theme.base.space[2], fontSize: theme.base.text.sm, lineHeight: 21 },
  sheetActions: { flexDirection: 'row', gap: theme.base.space[3], marginTop: theme.base.space[5] },
  row: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[3], borderTopWidth: 1 },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  action: { minHeight: 44, alignSelf: 'flex-start', justifyContent: 'center' },
  dim: { opacity: 0.5 },
}));
