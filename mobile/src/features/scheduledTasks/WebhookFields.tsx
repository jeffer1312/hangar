import { Fragment, useState } from 'react';
import { CI_FIELDS, ciFailedTrigger, filterFrom, filterText, GITHUB_SIGNATURE, isCiFailed, MAX_WEBHOOK_FILTERS, otherTrigger, WEBHOOK_OPS, type WebhookCapability, type WebhookFilter, type WebhookOp, type WebhookTrigger } from '@hangar/core';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { SettingRow } from '../create/SettingRow';
import { capabilityText, conditionsText, knownField, opName } from './webhookText';
import * as m from '@hangar/core/src/paraglide/messages';

const JOIN_MINUTES = [1, 2, 5, 10, 30, 60];
const checked = (on: boolean) => (on ? 'on' as const : 'off' as const);

/** O gatilho por webhook no editor da tarefa. O texto de "é um de" fica em rascunho: a vírgula do meio da digitação some ao virar lista. */
export function WebhookFields({ value, onChange, disabled, capability }: {
  value: WebhookTrigger; onChange: (value: WebhookTrigger) => void; disabled: boolean; capability?: WebhookCapability;
}) {
  const [open, setOpen] = useState(false);
  const [texts, setTexts] = useState<Record<number, string>>({});
  const github = value.source === 'github';
  const patch = (next: Partial<WebhookTrigger>) => onChange({ ...value, ...next });
  const replace = (next: WebhookTrigger) => { setTexts({}); onChange(next); };
  const setFilters = (filters: WebhookFilter[]) => { setTexts({}); patch({ filters }); };
  const setFilter = (index: number, next: WebhookFilter) => patch({ filters: value.filters.map((filter, i) => (i === index ? next : filter)) });
  const { signature, coalesce } = value;
  const joinText = coalesce ? m.scheduled_webhook_join_minutes({ minutes: coalesce.minutes }) : m.scheduled_webhook_join_off();
  return <>
    {capability?.available === false ? <Notice error text={capabilityText(capability.reason)} /> : null}
    <MachineGroup>
      <SettingRow icon="Link" label={m.scheduled_webhook_source()} value={github ? m.scheduled_webhook_github() : m.scheduled_webhook_other()} disabled={disabled}
        actions={[{ id: 'github', title: m.scheduled_webhook_github(), state: checked(github) }, { id: 'other', title: m.scheduled_webhook_other(), state: checked(!github) }]}
        onAction={(id) => { if (id !== value.source) replace(id === 'github' ? ciFailedTrigger() : otherTrigger()); }} />
      {github ? <SettingRow icon="Bell" label={m.scheduled_webhook_notice()} value={isCiFailed(value) ? m.scheduled_webhook_ci() : m.scheduled_webhook_custom()} disabled={disabled}
        actions={[{ id: 'ci', title: m.scheduled_webhook_ci(), state: checked(isCiFailed(value)) }, { id: 'custom', title: m.scheduled_webhook_custom(), state: checked(!isCiFailed(value)) }]}
        // A tela não mostra o `continue_by`: escolher o aviso pronto de novo não o apaga.
        onAction={(id) => { if (id === 'ci') replace({ ...ciFailedTrigger(), ...(value.continue_by ? { continue_by: value.continue_by } : {}) }); else setOpen(true); }} /> : null}
      <MachineRow title={m.scheduled_webhook_only_when()} value={conditionsText(value.filters.length)} expanded={open} disabled={disabled} onPress={() => setOpen(!open)} />
      {open ? <>
        {value.filters.map((filter, i) => {
          const known = knownField(filter.path);
          return <Fragment key={i}>
            {known ? <MachineRow title={known} /> : <MachineField label={m.scheduled_webhook_condition_field()} value={filter.path} placeholder={m.scheduled_webhook_condition_field_hint()} editable={!disabled}
              onChangeText={(path) => setFilter(i, { ...filter, path: path.trim() })} />}
            <SettingRow icon="ListFilter" label={m.scheduled_webhook_condition_op()} value={opName(filter.op)} disabled={disabled}
              actions={WEBHOOK_OPS.map((op) => ({ id: op, title: opName(op), state: checked(op === filter.op) }))}
              onAction={(op) => { setFilter(i, filterFrom(filter.path, op as WebhookOp, texts[i] ?? filterText(filter))); }} />
            {filter.op === 'exists' ? null : <MachineField label={m.scheduled_webhook_condition_value()} value={texts[i] ?? filterText(filter)} editable={!disabled}
              placeholder={filter.op === 'in' ? m.scheduled_webhook_condition_values_hint() : undefined}
              onChangeText={(text) => { setTexts((old) => ({ ...old, [i]: text })); setFilter(i, filterFrom(filter.path, filter.op, text)); }} />}
            <MachineRow title={m.scheduled_webhook_condition_remove()} accessibilityLabel={`${m.scheduled_webhook_condition_remove()}: ${known ?? filter.path}`} danger disabled={disabled}
              onPress={() => setFilters(value.filters.filter((_, at) => at !== i))} />
          </Fragment>;
        })}
        <MachineRow title={m.scheduled_webhook_condition_add()} action disabled={disabled || value.filters.length >= MAX_WEBHOOK_FILTERS}
          onPress={() => setFilters([...value.filters, { path: '', op: 'eq', value: '' }])} />
      </> : null}
    </MachineGroup>
    {open ? <MachineHelp>{m.scheduled_webhook_conditions_hint()}</MachineHelp> : null}
    <MachineGroup>
      <MachineRow title={m.scheduled_webhook_signature()} description={signature ? m.scheduled_webhook_signature_hint() : m.scheduled_webhook_signature_off()} checked={!!signature} selected={!!signature} disabled={disabled}
        onPress={() => patch({ signature: signature ? null : { ...GITHUB_SIGNATURE } })} />
      {signature && !github ? <>
        <MachineField label={m.scheduled_webhook_signature_header()} value={signature.header} editable={!disabled} onChangeText={(header) => patch({ signature: { ...signature, header: header.trim() } })} />
        <MachineField label={m.scheduled_webhook_signature_prefix()} value={signature.prefix} editable={!disabled} onChangeText={(prefix) => patch({ signature: { ...signature, prefix } })} />
        <SettingRow icon="Hash" label={m.scheduled_webhook_signature_format()} value={signature.encoding === 'hex' ? m.scheduled_webhook_signature_hex() : m.scheduled_webhook_signature_base64()} disabled={disabled}
          actions={[{ id: 'hex', title: m.scheduled_webhook_signature_hex() }, { id: 'base64', title: m.scheduled_webhook_signature_base64() }]}
          onAction={(encoding) => patch({ signature: { ...signature, encoding: encoding as 'hex' | 'base64' } })} />
      </> : null}
      <SettingRow icon="Clock" label={m.scheduled_webhook_join()} value={joinText} disabled={disabled}
        actions={[{ id: '0', title: m.scheduled_webhook_join_off(), state: checked(!coalesce) },
          ...[...new Set([...JOIN_MINUTES, ...(coalesce ? [coalesce.minutes] : [])])].sort((a, b) => a - b)
            .map((minutes) => ({ id: String(minutes), title: m.scheduled_webhook_join_minutes({ minutes }), state: checked(coalesce?.minutes === minutes) }))]}
        onAction={(id) => patch({ coalesce: id === '0' ? null : { key: coalesce?.key ?? (github ? CI_FIELDS.commit : ''), minutes: Number(id) } })} />
      {coalesce && !github ? <MachineField label={m.scheduled_webhook_join_field()} value={coalesce.key} placeholder="body.id" editable={!disabled}
        onChangeText={(key) => patch({ coalesce: { ...coalesce, key: key.trim() } })} /> : null}
    </MachineGroup>
    <MachineHelp>{github ? m.scheduled_webhook_join_hint() : m.scheduled_webhook_join_other_hint()}</MachineHelp>
    <MachineHelp>{m.scheduled_webhook_kept_hint()}</MachineHelp>
  </>;
}
