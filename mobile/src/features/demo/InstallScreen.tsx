import { useState } from 'react';
import { Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { Segmented } from '../config/Segmented';
import { INSTALL_COMMAND, installOsLabel, shareInstall, type InstallOs } from './installLink';
import { DemoButton, Step } from './parts';
import * as m from '@hangar/core/src/paraglide/messages';

/** Os três passos, sem cabeçalho nem rolagem: a rota `/install` e a inicial do tablet põem os seus. */
export function InstallSteps() {
  const router = useRouter();
  const c = useSettingsColors();
  const [os, setOs] = useState<InstallOs>('windows');
  return <View style={styles.steps}>
    <Text style={[styles.intro, { color: c.muted }]}>{m.install_intro()}</Text>
    <Step n={1} title={m.install_open_title()} text={m.install_open_text()}>
      <Segmented<InstallOs> label={m.install_os()} value={os} onChange={setOs} minHeight={44}
        options={[{ v: 'windows', label: installOsLabel('windows') }, { v: 'unix', label: installOsLabel('unix') }]} />
      <Text selectable style={[styles.command, { color: c.text, borderColor: c.border }]}>{INSTALL_COMMAND[os]}</Text>
      <DemoButton icon="Share" label={m.install_send()} onPress={() => { void shareInstall(os); }} />
    </Step>
    <Step n={2} title={m.install_account_title()} text={m.install_account_text()} />
    <Step n={3} title={m.install_release_title()} text={m.install_release_text()} />
    <DemoButton kind="primary" label={m.connect_create_free()} onPress={() => router.push('/connect?mode=create' as never)} />
    <DemoButton kind="link" label={m.install_doubt()} onPress={() => router.push('/help' as never)} />
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  steps: { gap: theme.base.space[4] },
  intro: { fontSize: theme.base.text.sm, lineHeight: 21 },
  command: { ...theme.type.mono, borderWidth: 1, borderRadius: theme.base.radius.sm, padding: theme.base.space[3] },
}));
