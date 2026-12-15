import { useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { deleteAssistantNote, putAssistantSettings, type AssistantStatus, type Server } from '@hangar/core';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { SettingRow } from '../create/SettingRow';
import { useSettingsColors } from '../config/colors';
import { taskWeekdays } from '../scheduledTasks/TaskRow';
import { haptic } from '../../ui/haptics';
import { formatBudget, parseTimes } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

const MODELS = ['sonnet', 'opus', 'haiku'];

/** Configurações do Assistente: ligado, horários, dias, modelo, teto por rodada, máquina e as notas apagáveis. */
export function AssistantSettingsView({ server, status, onSaved }: { server: Server; status: AssistantStatus; onSaved: (status: AssistantStatus) => void }) {
  const c = useSettingsColors();
  const s = status.settings;
  const [enabled, setEnabled] = useState(s.enabled);
  const [times, setTimes] = useState(s.times.join(', '));
  const [days, setDays] = useState(s.weekdays);
  const [model, setModel] = useState(s.model);
  const [budget, setBudget] = useState(formatBudget(s.budget_usd));
  const [notes, setNotes] = useState(s.notes);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [saved, setSaved] = useState('');
  const names = taskWeekdays();

  const save = async () => {
    const parsedTimes = parseTimes(times);
    const parsedBudget = Number(budget.replace(',', '.'));
    if (!parsedTimes) { setError(m.assistant_settings_times_invalid()); return; }
    if (!Number.isFinite(parsedBudget) || parsedBudget <= 0) { setError(m.assistant_settings_budget_invalid()); return; }
    setBusy(true); setError(''); setSaved('');
    try {
      const settings = await putAssistantSettings(server, { enabled, times: parsedTimes, weekdays: [...days].sort(), model, budget_usd: parsedBudget });
      haptic.success(); setSaved(m.assistant_settings_saved());
      onSaved({ ...status, enabled: settings.enabled, settings });
    } catch (e) { haptic.error(); setError(e instanceof Error ? e.message : m.assistant_error_generic()); }
    finally { setBusy(false); }
  };
  const removeNote = async (id: string) => {
    setBusy(true); setError('');
    try {
      await deleteAssistantNote(server, id);
      const left = notes.filter((n) => n.id !== id);
      setNotes(left);
      onSaved({ ...status, settings: { ...status.settings, notes: left } });
    } catch (e) { haptic.error(); setError(e instanceof Error ? e.message : m.assistant_error_generic()); }
    finally { setBusy(false); }
  };

  return <ScrollView contentContainerStyle={styles.page} keyboardShouldPersistTaps="handled">
    <MachineGroup>
      <MachineRow title={m.assistant_settings_enabled()} checked={enabled} disabled={busy} onPress={() => { haptic.selection(); setEnabled((v) => !v); }} />
      <MachineRow title={m.assistant_settings_machine()} value={status.machine} />
    </MachineGroup>
    <MachineGroup>
      <MachineField label={m.assistant_settings_times()} value={times} onChangeText={setTimes} placeholder="08:00, 14:00" editable={!busy} />
    </MachineGroup>
    <MachineHelp>{m.assistant_settings_times_hint()}</MachineHelp>
    <View style={styles.days} accessibilityLabel={m.assistant_settings_days()}>
      {[1, 2, 3, 4, 5, 6, 0].map((day) => {
        const on = days.includes(day);
        return <Pressable key={day} accessibilityRole="checkbox" accessibilityLabel={names[day]} accessibilityState={{ checked: on, disabled: busy }} disabled={busy}
          onPress={() => { haptic.selection(); setDays(on ? days.filter((d) => d !== day) : [...days, day]); }}
          style={[styles.day, { borderColor: on ? c.accentText : c.borderStrong, backgroundColor: on ? c.accentDim : 'transparent' }]}>
          <Text style={[styles.dayText, { color: on ? c.accentText : c.muted }]}>{names[day]}</Text>
        </Pressable>;
      })}
    </View>
    <MachineGroup>
      <SettingRow icon="Sparkles" label={m.assistant_settings_model()} value={model} disabled={busy}
        actions={[...new Set([...MODELS, s.model])].map((id) => ({ id, title: id, state: id === model ? 'on' as const : 'off' as const }))} onAction={setModel} />
      <MachineField label={m.assistant_settings_budget()} value={budget} onChangeText={setBudget} keyboardType="decimal-pad" editable={!busy} />
    </MachineGroup>
    <MachineHelp>{m.assistant_settings_notes()}</MachineHelp>
    <MachineGroup>
      {notes.length ? notes.map((note) => <MachineRow key={note.id} title={note.text} value={m.assistant_settings_delete_note()} valueTone="error" disabled={busy}
        accessibilityLabel={`${m.assistant_settings_delete_note()}: ${note.text}`} onPress={() => void removeNote(note.id)} />)
        : <MachineRow title={m.assistant_settings_notes_empty()} />}
    </MachineGroup>
    {error ? <Notice text={error} error /> : null}
    {saved ? <Notice text={saved} /> : null}
    <MachineGroup><MachineRow title={m.assistant_settings_save()} action disabled={busy} onPress={() => void save()} /></MachineGroup>
  </ScrollView>;
}

const styles = StyleSheet.create((theme) => ({
  page: { padding: theme.base.space[3], gap: theme.base.space[3], paddingBottom: theme.base.space[8] },
  days: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1] },
  day: { minHeight: 44, minWidth: 44, alignItems: 'center', justifyContent: 'center', borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[2] },
  dayText: { fontSize: theme.base.text.xs },
}));
