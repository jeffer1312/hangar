import type { ReactElement } from 'react';
import { CLAUDE_EFFORTS_ALL, claudeModelOf, claudeModelPatch, type MemoryModelOption } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { effortLabel } from '../pills/pills';
import { ChoiceSheet, type useSheet } from './MemorySheets';
import { Row, Value } from './pageParts';

type Picker = ReturnType<typeof useSheet<'model' | 'effort'>>;
export type ClaudeModelProps = {
  options: readonly MemoryModelOption[]; model: string; effort: string | null | undefined;
  modelTitle: string; effortTitle: string; picker: Picker;
};

const nameOf = (o: MemoryModelOption) => o.name ?? o.label;

/** As linhas "Modelo" e "Esforço". Devolve a lista, e não um componente, porque o `Group` traça a divisória entre os filhos diretos. */
export function claudeModelRows({ options, model, effort, modelTitle, effortTitle, picker, busy, note }: ClaudeModelProps & {
  busy: boolean; note?: string;
}): ReactElement[] {
  const current = claudeModelOf(options, model);
  const levels = current.efforts ?? [];
  const kind = current.latest ? m.mobile_memory_model_follows() : m.mobile_memory_model_pinned();
  return [
    <Row key="model" title={modelTitle} description={note ? `${kind}\n${note}` : kind} chevron disabled={busy}
      right={<Value text={nameOf(current)} />} onPress={() => picker.show('model')} />,
    <Row key="effort" title={effortTitle} description={levels.length ? undefined : m.mobile_memory_effort_unsupported()} chevron
      disabled={busy || (!levels.length && !effort)} right={<Value text={effort && levels.length ? effortLabel(effort) : m.mobile_memory_effort_default()} />}
      onPress={() => picker.show('effort')} />,
  ];
}

/** A folha da linha tocada. `defaultModel` leva " · padrão" na lista. */
export function ClaudeModelSheet({ options, model, effort, modelTitle, effortTitle, picker, defaultModel, onChange }: ClaudeModelProps & {
  defaultModel: string; onChange: (patch: { model?: string; effort?: string }) => void;
}) {
  if (!picker.value) return null;
  const shared = { open: picker.open, onClose: picker.close, onGone: picker.gone };
  if (picker.value === 'effort') {
    const levels = CLAUDE_EFFORTS_ALL.filter((level) => claudeModelOf(options, model).efforts?.includes(level));
    return <ChoiceSheet {...shared} title={effortTitle}
      options={['', ...levels].map((id) => ({ id, title: id ? effortLabel(id) : m.mobile_memory_effort_default(), selected: id === (effort ?? '') }))}
      onPick={(id) => onChange({ effort: id })} />;
  }
  const listed = options.some((o) => o.id === model) ? options : [...options, claudeModelOf(options, model)];
  const newest = listed.filter((o) => o.latest).map((o) => {
    const version = nameOf(o).replace(/^\D+/, '');
    const today = version ? m.mobile_memory_model_today({ version }) : '';
    return { id: o.id, title: nameOf(o).replace(/\s+[\d.]+$/, ''), section: m.mobile_memory_model_group_newest(),
      subtitle: [today, o.id === defaultModel ? m.mobile_memory_model_is_default() : ''].filter(Boolean).join(' · ') || undefined, selected: o.id === model };
  });
  const pinned = listed.filter((o) => !o.latest).map((o) => ({ id: o.id, title: nameOf(o), section: m.mobile_memory_model_group_pinned(), selected: o.id === model }));
  return <ChoiceSheet {...shared} title={modelTitle} options={[...newest, ...pinned]} onPick={(id) => onChange(claudeModelPatch(options, id, effort))} />;
}
