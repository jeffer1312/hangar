import { lazy, Suspense, useState } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { isOwnMachine, type ChatEvent, type NightChoiceMeta } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useServers } from '../../stores/servers';
import { NoticePill } from '../../chat/NoticeParts';
import { useSettingsColors, withAlpha } from '../config/colors';
import { nightClock } from './model';
import { actNight, nightActKey, useNight } from './store';

// A conversa não carrega a folha enquanto ninguém toca em Trocar.
const NightChangeSheet = lazy(() => import('./NightChangeSheet').then((sheet) => ({ default: sheet.NightChangeSheet })));

/** A nota da escolha feita sem o dono; `null` quando falta o que o Trocar precisa. */
export function nightChoiceMeta(event: ChatEvent): NightChoiceMeta | null {
  const meta = event.notice_meta;
  if (meta?.kind !== 'night_choice' || !meta.report_id || !meta.choice_id || typeof meta.at !== 'number') return null;
  return { kind: 'night_choice', report_id: meta.report_id, choice_id: meta.choice_id, at: meta.at, question: meta.question ?? '',
    answer: meta.answer ?? null, options: meta.options ?? [], changed_to: meta.changed_to ?? null };
}

export function nightChoiceTexts(meta: Pick<NightChoiceMeta, 'answer' | 'at' | 'changed_to'>): { title: string; detail: string } {
  const time = nightClock(meta.at);
  if (meta.changed_to) return { title: meta.changed_to, detail: m.night_note_changed({ answer: meta.changed_to }) };
  return meta.answer ? { title: meta.answer, detail: m.night_note_recommended({ time }) } : { title: '', detail: m.night_note_decided({ time }) };
}

/** Na conversa: o que foi escolhido durante a noite, com o Trocar. A nota trocada volta no mesmo lugar. */
export function NightChoiceLine({ meta, serverId }: { meta: NightChoiceMeta; serverId?: string }) {
  const c = useSettingsColors();
  const mine = useServers((s) => s.servers.some((server) => server.id === serverId && isOwnMachine(server)));
  const act = useNight((s) => (serverId ? s.acts[nightActKey(serverId, meta.choice_id)] : undefined));
  const [sheet, setSheet] = useState<'never' | 'open' | 'closed'>('never');
  const { title, detail } = nightChoiceTexts(meta);
  const send = (answer: string) => {
    if (!serverId) return;
    void actNight(serverId, { action: 'change', id: meta.report_id, item: meta.choice_id, answer }).then((ok) => {
      if (ok) { haptic.success(); setSheet('closed'); } else haptic.error();
    });
  };
  return (
    <View style={[styles.line, { backgroundColor: c.accentDim, borderColor: withAlpha(c.accent, 0.35) }]}>
      <Icon name="Moon" size={15} color={c.accentText} />
      <View style={styles.texts}>
        {title ? <Text style={[styles.title, { color: c.text }]}>{title}</Text> : null}
        <Text style={[styles.detail, { color: c.muted }]}>{detail}</Text>
      </View>
      {mine ? <NoticePill label={m.night_change()} onPress={() => setSheet('open')} /> : null}
      {sheet !== 'never' ? <Suspense fallback={null}>
        <NightChangeSheet open={sheet === 'open'} question={meta.question} options={meta.options} answer={meta.answer} changedTo={meta.changed_to}
          busy={act?.state === 'sending'} error={act?.state === 'failed' ? act.error : null} onSend={send} onClose={() => setSheet('closed')} />
      </Suspense> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  line: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  texts: { flex: 1, minWidth: 0 },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  detail: { fontSize: theme.base.text.xs },
}));
