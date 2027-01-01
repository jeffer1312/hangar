import { useEffect } from 'react';
import { ActivityIndicator, Text, TextInput, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { ASSISTANT_PERSONALITY_MAX, personalityLength, type Server } from '@hangar/core';
import { Button, SavedIndicator, usePalette } from './AssistantPageParts';
import { LookNotice } from './BoardParts';
import { useAssistantLive } from './model';
import { keepMyPersonality, NO_PERSONALITY, readPersonality, retryPersonality, showPersonality, takeTheirPersonality, usePersonality, writePersonality } from './personality';
import * as m from '@hangar/core/src/paraglide/messages';

/** "Escrever": o `personality.md`, que grava sozinho na pausa. `autoFocus`: a pessoa acabou de tocar em "Escrever". */
export function PersonalityField({ server, autoFocus }: { server: Server; autoFocus: boolean }) {
  const p = usePalette();
  const { saved, draft, theirs, saving, error } = usePersonality((s) => s[server.id]) ?? NO_PERSONALITY;
  const lookRev = useAssistantLive((s) => s.byServer[server.id]?.lookRev);
  useEffect(() => { readPersonality(server); }, [server, lookRev]);
  useEffect(() => showPersonality(server.id), [server.id]);
  const notice = error ? <LookNotice text={m.assistant_personality_failed({ error })} failed action={m.assistant_retry()} a11yLabel={m.assistant_personality_retry()}
    onPress={() => retryPersonality(server)} /> : null;
  const text = (draft ?? saved)?.text;
  if (text === undefined) return <View style={styles.box}>
    {notice ?? <View style={styles.loading}><ActivityIndicator color={p.sub} /><Text style={[styles.hint, { color: p.sub }]}>{m.assistant_loading()}</Text></View>}
  </View>;
  const count = personalityLength(text);
  const long = count > ASSISTANT_PERSONALITY_MAX;
  const waiting = saving || !!draft;
  return <View style={styles.box}>
    <TextInput value={text} onChangeText={(next) => writePersonality(server, next)} multiline autoFocus={autoFocus} textAlignVertical="top"
      placeholder={m.assistant_personality_placeholder()} placeholderTextColor={p.ter} accessibilityLabel={m.assistant_personality_label()}
      style={[styles.input, { color: p.ink, backgroundColor: p.canvas, borderColor: long ? p.danger : p.line2 }]} />
    <View style={styles.under}>
      <View style={styles.status}>
        {long ? <Text accessibilityRole="alert" style={[styles.hint, { color: p.danger }]}>{m.assistant_personality_too_long()}</Text>
          : error || theirs ? null : <SavedIndicator state={waiting ? 'saving' : 'saved'} text={waiting ? m.assistant_page_saving() : m.assistant_page_saved_auto()} />}
      </View>
      <Text style={[styles.count, { color: long ? p.danger : p.ter }]}>{m.assistant_page_count({ count, max: ASSISTANT_PERSONALITY_MAX })}</Text>
    </View>
    {notice}
    {theirs ? <View style={[styles.moved, { backgroundColor: p.s1, borderColor: p.line2 }]}>
      <Text accessibilityRole="alert" style={[styles.hint, { color: p.danger }]}>{m.assistant_personality_moved()}</Text>
      {theirs.text ? <Text selectable numberOfLines={6} style={[styles.hint, { color: p.sub }]}>{theirs.text}</Text> : null}
      <View style={styles.choices}>
        <Button label={m.assistant_personality_keep_mine()} onPress={() => keepMyPersonality(server)} />
        <Button label={m.assistant_personality_take_theirs()} onPress={() => takeTheirPersonality(server)} />
      </View>
    </View> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  box: { paddingTop: theme.base.space[3], gap: theme.base.space[2] },
  loading: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  // Com teto o campo rola por dentro, e o cursor não some atrás do teclado num texto longo.
  input: { minHeight: 120, maxHeight: 200, borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3],
    fontSize: theme.base.text.sm, lineHeight: 22 },
  under: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
  status: { flex: 1, minWidth: 0 },
  hint: { fontSize: theme.base.text.xs },
  count: { fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  moved: { gap: theme.base.space[2], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg },
  choices: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
}));
