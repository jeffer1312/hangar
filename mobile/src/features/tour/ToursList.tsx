import { Switch, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { mobileAreaSteps, mobileOverviewSteps, type MobileTourId, type TourHomeMode } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { SectionCard } from '../config/SectionCard';
import { SettingsRow } from '../config/SettingsRow';

// Sem o estado do tour nem os servidores: a miniatura da novidade usa estas linhas fora do app.
export type TourEntry = { id: MobileTourId; title: string; detail: string; reason: string | null };

const stepsText = (n: number) => (n === 1 ? m.native_tours_step() : m.native_tours_steps({ n }));

/** As linhas da folha Tours: a folha de verdade e a miniatura da novidade. */
export function ToursList({ entries, tipsOn, onOpen, onTips }: {
  entries: TourEntry[]; tipsOn: boolean; onOpen: (id: MobileTourId) => void; onTips: (on: boolean) => void;
}) {
  return <>
    <SectionCard>
      {entries.map((entry) => <View key={entry.id} style={entry.reason ? styles.off : null}>
        <SettingsRow title={entry.title} description={entry.reason ?? entry.detail} onPress={entry.reason ? undefined : () => onOpen(entry.id)} />
      </View>)}
    </SectionCard>
    <SectionCard>
      <SettingsRow title={m.native_tour_tips_show()} description={m.mobile_tours_tips_desc()}
        right={<Switch accessibilityLabel={m.native_tour_tips_show()} value={tipsOn} onValueChange={onTips} />} />
    </SectionCard>
  </>;
}

/**
 * Os textos das linhas com o que o app tem agora. `sessions` conta o que a tela inicial desenha (decide os passos);
 * `listed`: há sessão na lista. Sem ela, os tours de área ficam apagados com o motivo.
 */
export function tourEntries(sessions: number, home: TourHomeMode, seen: boolean, listed: boolean): TourEntry[] {
  const none = listed ? null : m.native_tours_need_session();
  const overview = stepsText(mobileOverviewSteps(sessions, home).length);
  return [
    { id: 'overview', title: m.native_tours_overview(), detail: seen ? `${overview} · ${m.native_tours_seen()}` : overview, reason: null },
    { id: 'list', title: m.native_tours_list(), detail: stepsText(mobileAreaSteps('list', sessions, home).length), reason: none },
    { id: 'conversation', title: m.native_tours_conversation(),
      detail: `${stepsText(mobileAreaSteps('conversation', sessions, home).length)} · ${m.mobile_tours_opens_last()}`, reason: none },
  ];
}

const styles = StyleSheet.create({ off: { opacity: 0.45 } });
