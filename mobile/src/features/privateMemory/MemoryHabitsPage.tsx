import { useCallback, useRef, useState } from 'react';
import { View } from 'react-native';
import { useFocusEffect } from 'expo-router';
import {
  errorText, intlLocale, memoryHabits, memoryHabitsAct, memoryHabitSkillDraft, memoryHabitSkillSave, type MemoryHabit, type MemoryHabits,
  type MemoryHabitsAction, type MemoryHabitsEngine, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { activityTime, capFillPercent, usd } from './memoryPageModel';
import { ChoiceSheet, InputSheet, useSheet } from './MemorySheets';
import { MemoryScreen } from './MemoryTab';
import { Foot, Group, LinkRow, Meter, Row, Section, StateRow, Switch, Value } from './pageParts';
import { failure, useMemoryServer } from './useMemoryPage';

const CAPS = [2, 5, 10, 20, 0];
const OTHER = 'other';
type Field = 'model' | 'trigger' | 'text';

const placeName = (project: string | null) => project ?? m.mobile_memory_habits_everywhere();
const capName = (cap: number | null) => (cap ? usd(cap, intlLocale()) : m.mobile_memory_habits_no_cap());

function engineId(data: MemoryHabits): string {
  if (data.engine.kind !== 'openrouter') return data.engine.kind;
  return data.engine.model === data.default_model ? 'deepseek' : OTHER;
}

function engineName(data: MemoryHabits): string {
  switch (engineId(data)) {
    case 'claude': return m.mobile_memory_habits_model_claude();
    case 'writer': return m.mobile_memory_habits_model_writer();
    case 'deepseek': return m.mobile_memory_habits_model_deepseek();
    default: return data.engine.kind === 'openrouter' ? data.engine.model : '';
  }
}

/** O que parou o aprendizado vem antes dos números. */
export function habitsStatus(data: MemoryHabits): { text: string; tone?: 'warn' } {
  if (!data.enabled) return { text: m.mobile_memory_habits_off() };
  if (data.capped) return { text: m.mobile_memory_habits_capped(), tone: 'warn' };
  if (data.problem === 'provider') return { text: m.mobile_memory_habits_problem_provider({ model: engineName(data) }), tone: 'warn' };
  if (data.problem) return { text: m.mobile_memory_habits_problem_reply({ model: engineName(data) }), tone: 'warn' };
  if (!data.last_at) return { text: m.mobile_memory_habits_waiting() };
  const active = data.habits.filter((h) => h.state === 'active').length;
  return { text: m.mobile_memory_habits_status({ when: activityTime(data.last_at), active, watching: data.habits.length - active }) };
}

/** Hábitos: ligar, o modelo e o gasto, o que já vale e o que ainda está em observação. */
export function MemoryHabitsPage() {
  const server = useMemoryServer();
  const [data, setData] = useState<MemoryHabits | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);
  const load = useCallback(() => {
    if (!server) return;
    const id = ++seq.current;
    memoryHabits(server).then(
      (next) => { if (id === seq.current) { setData(next); setError(''); } },
      (e: unknown) => { if (id === seq.current) setError(failure(e)); },
    );
  }, [server]);
  useFocusEffect(useCallback(() => { load(); return () => { ++seq.current; }; }, [load]));

  const run = useCallback(async <T,>(call: (server: Server) => Promise<T>): Promise<T | null> => {
    if (!server) return null;
    // Leitura que saiu antes da ação traria a página de antes dela.
    ++seq.current;
    setBusy(true);
    try { return await call(server); } catch (e) {
      toast.erro((e as { status?: number }).status === 409 ? m.mobile_memory_habits_conflict() : errorText(e));
      return null;
    } finally { setBusy(false); }
  }, [server]);
  const act = useCallback(async (action: MemoryHabitsAction, done?: string) => {
    const next = await run((target) => memoryHabitsAct(target, action));
    if (next) { setData(next); if (done) toast.ok(done); }
    return !!next;
  }, [run]);

  return (
    <MemoryScreen title={m.mobile_memory_habits()}>
      {!server ? <StateRow text={m.mobile_memory_no_server()} /> : error ? <StateRow text={error} error retryLabel={m.lista_tentar_novamente()} onRetry={load} />
        : data ? <Habits data={data} busy={busy} act={act} run={run} reload={load} /> : <StateRow text={m.comum_carregando()} />}
    </MemoryScreen>
  );
}

function Habits({ data, busy, act, run, reload }: {
  data: MemoryHabits; busy: boolean; act: (action: MemoryHabitsAction, done?: string) => Promise<boolean>;
  run: <T>(call: (server: Server) => Promise<T>) => Promise<T | null>; reload: () => void;
}) {
  const [open, setOpen] = useState('');
  const picker = useSheet<'model' | 'cap'>();
  const field = useSheet<{ field: Field; habit?: MemoryHabit }>();
  const skill = useSheet<{ place: string; ids: string[]; name: string; content: string }>();
  const status = habitsStatus(data);
  const paid = data.engine.kind === 'openrouter';
  const configure = (patch: { enabled?: boolean; engine?: MemoryHabitsEngine; month_cap_usd?: number }) => act({ action: 'configure', ...patch });
  const active = data.habits.filter((h) => h.state === 'active');
  const watching = data.habits.filter((h) => h.state !== 'active');
  const group = data.groups[0];
  const engine = engineId(data);
  const list = (habits: MemoryHabit[], empty: string) => (habits.length ? <Group plain>
    {habits.map((habit) => {
      const key = `${habit.place}/${habit.id}`;
      const ref = { place: habit.place, id: habit.id };
      const percent = `${Math.round(habit.confidence * 100)}%`;
      // As ações ficam fora da linha tocável: dentro dela o leitor de tela não as alcança.
      return <View key={key}><Row title={habit.text} description={`${habit.trigger} · ${placeName(habit.project)}`} chevron={open !== key}
        right={<Value text={percent} tone={habit.state === 'active' ? 'ok' : 'warn'} />} onPress={() => setOpen(open === key ? '' : key)} />
        {open === key ? <>
          <Foot>{evidence(habit).join('\n')}</Foot>
          {habit.state === 'active' ? null : <LinkRow label={m.mobile_memory_habits_approve()}
            onPress={() => void act({ action: 'approve', ...ref }, m.mobile_memory_habits_approved())} />}
          <LinkRow label={`${m.mobile_memory_habits_edit()}: ${m.mobile_memory_habits_field_text()}`} onPress={() => field.show({ field: 'text', habit })} />
          <LinkRow label={`${m.mobile_memory_habits_edit()}: ${m.mobile_memory_habits_field_trigger()}`} onPress={() => field.show({ field: 'trigger', habit })} />
          {habit.project === null ? null : <LinkRow label={m.mobile_memory_habits_use_everywhere()}
            onPress={() => void act({ action: 'everywhere', ...ref }, m.mobile_memory_habits_used_everywhere())} />}
          <LinkRow label={m.mobile_memory_habits_delete()} onPress={() => void act({ action: 'delete', ...ref }, m.mobile_memory_habits_deleted())} />
        </> : null}</View>;
    })}
  </Group> : <StateRow text={empty} />);

  return <>
    <Group plain>
      <Row title={m.mobile_memory_habits_title()} description={status.text} descriptionTone={status.tone}
        right={<Switch value={data.enabled} label={m.mobile_memory_habits_title()} disabled={busy} onChange={(enabled) => void configure({ enabled })} />} />
      <Row title={m.mobile_memory_habits_model()} chevron disabled={busy} right={<Value text={engineName(data)} />} onPress={() => picker.show('model')} />
      {paid ? <Row title={m.mobile_memory_habits_cap()} chevron disabled={busy} right={<Value text={capName(data.month_cap_usd)} />} onPress={() => picker.show('cap')} /> : null}
      {paid && data.enabled ? <Row title={m.mobile_memory_habits_spent({ value: usd(data.month_usd, intlLocale()) })}
        below={data.month_cap_usd ? <Meter percent={capFillPercent(data.month_usd, data.month_cap_usd)} /> : null} /> : null}
    </Group>
    {paid && !data.openrouter_available ? <Foot>{m.native_memory_page_sum_openrouter_off()}</Foot> : null}
    {data.enabled ? <>
      <Section title={m.mobile_memory_habits_active()}>{list(active, m.mobile_memory_habits_active_empty())}</Section>
      {group ? <Group plain><Row title={m.mobile_memory_habits_skill_offer({ n: group.ids.length, place: placeName(group.project) })}
        description={m.mobile_memory_habits_skill_sub()} chevron disabled={busy}
        onPress={() => void run((server) => memoryHabitSkillDraft(server, group.place, group.ids)).then((draft) => { if (draft) skill.show({ place: group.place, ids: group.ids, ...draft }); })} /></Group> : null}
      <Section title={m.mobile_memory_habits_watching()}>{list(watching, m.mobile_memory_habits_watching_empty())}</Section>
    </> : <Foot>{[m.mobile_memory_habits_how_1(), m.mobile_memory_habits_how_2(), m.mobile_memory_habits_how_3(), m.mobile_memory_habits_how_4()].join('\n\n')}</Foot>}

    {picker.value === 'model' ? <ChoiceSheet open={picker.open} onClose={picker.close} onGone={picker.gone} title={m.mobile_memory_habits_model()}
      options={[
        { id: 'deepseek', title: m.mobile_memory_habits_model_deepseek(), selected: engine === 'deepseek', disabled: !data.openrouter_available },
        { id: 'claude', title: m.mobile_memory_habits_model_claude(), selected: engine === 'claude', disabled: !data.claude_available },
        { id: 'writer', title: m.mobile_memory_habits_model_writer(), selected: engine === 'writer', disabled: !data.writer_available },
        { id: OTHER, title: m.mobile_memory_habits_model_other(), selected: engine === OTHER, disabled: !data.openrouter_available, again: true },
      ]}
      onPick={(id) => {
        if (id === OTHER) field.show({ field: 'model' });
        else void configure({ engine: id === 'deepseek' ? { kind: 'openrouter', model: data.default_model } : { kind: id as 'claude' | 'writer' } });
      }} /> : null}
    {picker.value === 'cap' ? <ChoiceSheet open={picker.open} onClose={picker.close} onGone={picker.gone} title={m.mobile_memory_habits_cap()}
      options={CAPS.map((cap) => ({ id: String(cap), title: capName(cap), selected: cap === (data.month_cap_usd ?? 0) }))}
      onPick={(id) => void configure({ month_cap_usd: Number(id) })} /> : null}
    {field.value ? <FieldSheet value={field.value} open={field.open} onClose={field.close} onGone={field.gone} data={data} act={act} /> : null}
    {skill.value ? <InputSheet open={skill.open} onClose={skill.close} onGone={skill.gone} title={m.mobile_memory_habits_skill_name()}
      hint={skill.value.content} value={skill.value.name}
      onSave={async (name) => {
        const saved = await run((server) => memoryHabitSkillSave(server, { ...skill.value!, name: name.trim() }));
        if (saved) { toast.ok(m.mobile_memory_habits_skill_saved({ path: saved.path })); reload(); }
        return !!saved;
      }} /> : null}
  </>;
}

/** De onde o hábito veio e se está sendo usado. */
function evidence(habit: MemoryHabit): string[] {
  return [
    m.mobile_memory_habits_count({ n: habit.count, sessions: habit.sessions }),
    habit.quote ? m.mobile_memory_habits_quote({ text: habit.quote }) : '',
    habit.other_projects ? m.mobile_memory_habits_other_projects({ n: habit.other_projects }) : '',
    habit.state === 'active' ? m.mobile_memory_habits_delivered({ n: habit.delivered }) : '',
    m.mobile_memory_habits_last_seen({ when: activityTime(habit.last_seen) }),
  ].filter(Boolean);
}

function FieldSheet({ value: { field, habit }, open, onClose, onGone, data, act }: {
  value: { field: Field; habit?: MemoryHabit }; open: boolean; onClose: () => void; onGone: () => void; data: MemoryHabits;
  act: (action: MemoryHabitsAction) => Promise<boolean>;
}) {
  const title = { model: m.mobile_memory_habits_model_id, trigger: m.mobile_memory_habits_field_trigger, text: m.mobile_memory_habits_field_text }[field]();
  const value = habit ? (field === 'trigger' ? habit.trigger : habit.text) : data.engine.kind === 'openrouter' ? data.engine.model : '';
  return <InputSheet open={open} onClose={onClose} onGone={onGone} title={title} value={value} onSave={(raw) => {
    const next = raw.trim();
    if (!next) return false;
    if (!habit) return act({ action: 'configure', engine: { kind: 'openrouter', model: next } });
    return act({ action: 'edit', place: habit.place, id: habit.id, trigger: habit.trigger, text: habit.text, [field]: next });
  }} />;
}
