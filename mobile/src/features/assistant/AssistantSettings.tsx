import { useEffect, useState } from 'react';
import { ScrollView } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import {
  deleteAssistantNote, discoverAssistant, errorText, getAssistant, parseAssistantTimes, putAssistantBeta, putAssistantSettings, type AssistantPlace,
  type AssistantStatus,
  type Server,
} from '@hangar/core';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { SettingRow } from '../create/SettingRow';
import { WeekdayChips } from '../scheduledTasks/WeekdayChips';
import { haptic } from '../../ui/haptics';
import { useServers } from '../../stores/servers';
import { formatBudget } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

const MODELS = ['sonnet', 'opus', 'haiku'];

/** Configurações do Assistente: ligado, horários, dias, modelo, teto por rodada, máquina e as notas apagáveis. */
export function AssistantSettingsView({ server, status, onSaved, onMoved }: {
  server: Server; status: AssistantStatus; onSaved: (status: AssistantStatus) => void; onMoved: () => void;
}) {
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
  const [machine, setMachine] = useState(server.id);
  const [others, setOthers] = useState<AssistantPlace[]>([]);
  useEffect(() => {
    let live = true;
    void discoverAssistant(useServers.getState().servers).then((found) => {
      if (live) setOthers(found.answers.flatMap((a) => (a.status && a.server.id !== server.id ? [{ server: a.server, status: a.status }] : [])));
    });
    return () => { live = false; };
  }, [server.id]);
  const places = [{ server, status }, ...others];
  const target = places.find((p) => p.server.id === machine) ?? places[0];
  const moving = enabled && target.server.id !== server.id;

  const save = async () => {
    const parsedTimes = parseAssistantTimes(times);
    const parsedBudget = Number(budget.replace(',', '.'));
    if (!parsedTimes) { setError(m.assistant_settings_times_invalid()); return; }
    if (!Number.isFinite(parsedBudget) || parsedBudget <= 0) { setError(m.assistant_settings_budget_invalid()); return; }
    setBusy(true); setError(''); setSaved('');
    const input = { enabled, times: parsedTimes, weekdays: [...days].sort(), model, budget_usd: parsedBudget };
    try {
      if (moving) {
        // Fora do Beta a escolhida não roda: liga antes, e a falha aqui ainda não mexeu em nada.
        if (target.status.settings.beta !== true) await putAssistantBeta(target.server, true);
        // Desliga a dona primeiro; senão ela, ligada antes, continuaria vencendo.
        await putAssistantSettings(server, { ...input, enabled: false });
        try { await putAssistantSettings(target.server, input); }
        catch (e) {
          // A escolhida recusou: religa a dona; se nem isso passar, o aviso diz que ele ficou desligado.
          await putAssistantSettings(server, input).catch(() => { throw new Error(m.assistant_settings_move_left_off()); });
          throw e;
        }
        haptic.success();
        onMoved();
        return;
      }
      const settings = await putAssistantSettings(server, input);
      haptic.success(); setSaved(m.assistant_settings_saved());
      // A próxima rodada e o resto do estado saem da máquina, que recalculou com a configuração nova.
      let fresh: AssistantStatus;
      try { fresh = await getAssistant(server); }
      catch { fresh = { ...status, settings }; setError(m.assistant_status_stale()); }
      onSaved(fresh);
    } catch (e) { haptic.error(); setError(errorText(e)); }
    finally { setBusy(false); }
  };
  const removeNote = async (id: string) => {
    setBusy(true); setError('');
    try {
      await deleteAssistantNote(server, id);
      const left = notes.filter((n) => n.id !== id);
      setNotes(left);
      onSaved({ ...status, settings: { ...status.settings, notes: left } });
    } catch (e) { haptic.error(); setError(errorText(e)); }
    finally { setBusy(false); }
  };

  return <ScrollView contentContainerStyle={styles.page} keyboardShouldPersistTaps="handled">
    <MachineGroup>
      <MachineRow title={m.assistant_settings_enabled()} checked={enabled} disabled={busy} onPress={() => { haptic.selection(); setEnabled((v) => !v); }} />
    </MachineGroup>
    <MachineGroup>
      <SettingRow icon="Server" label={m.assistant_settings_machine()} value={placeName(target)} disabled={busy || !enabled}
        actions={places.map((p) => ({ id: p.server.id, title: placeName(p), state: p.server.id === machine ? 'on' as const : 'off' as const }))}
        onAction={(id) => { haptic.selection(); setMachine(id); }} />
    </MachineGroup>
    <MachineHelp>{m.native_assistant_machine_hint()}</MachineHelp>
    <MachineGroup>
      <MachineField label={m.assistant_settings_times()} value={times} onChangeText={setTimes} placeholder="08:00, 14:00" editable={!busy} />
    </MachineGroup>
    <MachineHelp>{m.assistant_settings_times_hint()}</MachineHelp>
    <WeekdayChips value={days} disabled={busy} label={m.assistant_settings_days()} onChange={(next) => { haptic.selection(); setDays(next); }} />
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

const placeName = (p: AssistantPlace) => p.status.machine || p.server.label;

const styles = StyleSheet.create((theme) => ({
  page: { padding: theme.base.space[3], gap: theme.base.space[3], paddingBottom: theme.base.space[8] },
}));
