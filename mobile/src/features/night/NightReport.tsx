import { useEffect, useRef } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { nightWaitingOpen, type NightJoined } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from '../config/colors';
import { NightCard, NightChoiceCard, NightFinishedCard, NightWaitingCard } from './NightItems';
import { NightPage, useNights } from './NightPage';
import { NightRing, useNightTones } from './NightRing';
import { nightDates } from './model';
import { markNightOpened } from './opened';
import { nightActKey, refreshNight, seeNight, useNight } from './store';

export type NightListKind = 'waiting' | 'choices' | 'finished';
const LIST_TITLE: Record<NightListKind, () => string> = { waiting: m.night_waiting, choices: m.night_choices, finished: m.night_finished };

/** O que a pessoa acabou de autorizar continua na tela, dizendo "Autorizado". */
function useOpenWaiting(night: NightJoined | undefined) {
  const acts = useNight((s) => s.acts);
  return (night?.waiting ?? []).filter((item) => !item.resolved || acts[nightActKey(item.serverId, item.id)]?.state === 'done');
}

/** "Bom dia": o resumo da noite. Sem `id`, a mais nova. */
export function NightReport({ id }: { id: string | null }) {
  const router = useRouter();
  const c = useSettingsColors();
  const tones = useNightTones();
  const { nights, loading } = useNights();
  const night = id ? nights.find((item) => item.id === id) : nights[0];
  const waiting = useOpenWaiting(night);
  // Aberta pelo aviso, a noite não abre outra vez sozinha na leitura que vem logo depois.
  const shown = night?.id ?? id;
  useEffect(() => { if (shown) markNightOpened(shown); }, [shown]);
  const seen = useRef<string | null>(null);
  useEffect(() => {
    // Espera a leitura acabar: a máquina que responde por último também precisa ser marcada.
    if (loading || !night || night.seen || seen.current === night.id) return;
    seen.current = night.id;
    void seeNight(night).then(() => refreshNight());
  }, [loading, night]);

  const open = night ? nightWaitingOpen(night) : 0;
  const counts: [number, number, number] = [open, night?.choices.length ?? 0, night?.finished.length ?? 0];
  const kinds: NightListKind[] = ['waiting', 'choices', 'finished'];
  return (
    <NightPage title="" ready={!!night} loading={loading} empty={m.night_history_empty()}>
      {night ? <>
        <View>
          <Text style={[styles.hello, { color: c.text }]} accessibilityRole="header">{m.night_report_title()}</Text>
          <Text style={[styles.dates, { color: c.muted }]}>{nightDates(night)}</Text>
        </View>
        <NightCard>
          <View style={styles.summary} accessible accessibilityLabel={`${open} ${open === 1 ? m.night_waiting_ring_one() : m.night_waiting_ring()}`}>
            <NightRing counts={counts} />
            <Text style={[styles.summaryText, { color: c.text }]}>{open === 1 ? m.night_waiting_ring_one() : m.night_waiting_ring()}</Text>
          </View>
          {kinds.map((kind, index) => (
            <Pressable key={kind} disabled={!night[kind].length} accessibilityRole="button" accessibilityLabel={LIST_TITLE[kind]()} accessibilityValue={{ text: String(counts[index]) }}
              onPress={() => router.push({ pathname: '/night-list', params: { id: night.id, kind } } as never)}
              style={({ pressed }) => [styles.line, { borderTopColor: c.border }, pressed && { opacity: 0.6 }]}>
              <View style={[styles.dot, { backgroundColor: tones[index] }]} />
              <Text style={[styles.lineText, { color: c.text }]}>{LIST_TITLE[kind]()}</Text>
              <Text style={[styles.lineCount, { color: c.muted }]}>{counts[index]}</Text>
              {night[kind].length ? <Icon name="ChevronRight" size={16} color={c.faint} /> : null}
            </Pressable>
          ))}
        </NightCard>
        {waiting.length ? <>
          <Text style={[styles.section, { color: c.text }]} accessibilityRole="header">{m.night_start_here()}</Text>
          {waiting.map((item) => <NightWaitingCard key={nightActKey(item.serverId, item.id)} night={night.id} item={item} many={night.serverIds.length > 1} />)}
        </> : <Text style={[styles.quiet, { color: c.muted }]}>{m.night_nothing_waiting()}</Text>}
        {night.working.length ? <Text style={[styles.quiet, { color: c.faint }]}>{m.night_still_working({ names: night.working.map((item) => item.session).join(', ') })}</Text> : null}
        <Pressable onPress={() => router.push('/night-history' as never)} style={styles.history} accessibilityRole="button">
          <Text style={[styles.historyText, { color: c.accentText }]}>{m.night_history()}</Text>
        </Pressable>
      </> : null}
    </NightPage>
  );
}

/** Uma das linhas do resumo, aberta: tudo que esperou, foi escolhido ou terminou naquela noite. */
export function NightList({ id, kind }: { id: string; kind: NightListKind }) {
  const { nights, loading } = useNights();
  const night = nights.find((item) => item.id === id);
  const waiting = useOpenWaiting(night);
  const many = (night?.serverIds.length ?? 0) > 1;
  return (
    <NightPage title={LIST_TITLE[kind]()} ready={!!night} loading={loading} empty={m.night_history_empty()}>
      {!night ? null : kind === 'waiting'
        ? waiting.length ? waiting.map((item) => <NightWaitingCard key={nightActKey(item.serverId, item.id)} night={night.id} item={item} many={many} />)
          : <Nothing text={m.night_nothing_waiting()} />
        : kind === 'choices' ? night.choices.map((item) => <NightChoiceCard key={nightActKey(item.serverId, item.id)} night={night.id} item={item} many={many} />)
          : night.finished.map((item, index) => <NightFinishedCard key={`${item.serverId}:${index}`} item={item} many={many} />)}
    </NightPage>
  );
}

function Nothing({ text }: { text: string }) {
  const c = useSettingsColors();
  return <Text style={[styles.quiet, { color: c.muted }]}>{text}</Text>;
}

/** As noites guardadas nas máquinas, da mais nova à mais antiga. */
export function NightHistory() {
  const router = useRouter();
  const c = useSettingsColors();
  const { nights, loading } = useNights();
  return (
    <NightPage title={m.night_history()} ready={nights.length > 0} loading={loading} empty={m.night_history_empty()}>
      {nights.length ? <NightCard>
        {nights.map((night, index) => (
          <Pressable key={night.id} onPress={() => router.push({ pathname: '/night-report', params: { id: night.id } } as never)} accessibilityRole="button"
            style={({ pressed }) => [styles.line, { borderTopColor: index ? c.border : 'transparent' }, pressed && { opacity: 0.6 }]}>
            <Text style={[styles.lineText, { color: c.text }]}>{nightDates(night)}</Text>
            <Icon name="ChevronRight" size={16} color={c.faint} />
          </Pressable>
        ))}
      </NightCard> : null}
    </NightPage>
  );
}

const styles = StyleSheet.create((theme) => ({
  hello: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold },
  dates: { fontSize: theme.base.text.sm },
  summary: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4], paddingBottom: theme.base.space[2] },
  summaryText: { flex: 1, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold },
  line: { minHeight: 46, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderTopWidth: 1 },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  lineText: { flex: 1, fontSize: theme.base.text.sm },
  lineCount: { fontSize: theme.base.text.sm, fontVariant: ['tabular-nums'] },
  section: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, marginTop: theme.base.space[2] },
  quiet: { fontSize: theme.base.text.xs },
  history: { minHeight: 44, alignSelf: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  historyText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
}));
