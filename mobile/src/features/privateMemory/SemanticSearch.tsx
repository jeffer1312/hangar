import { useState } from 'react';
import { memorySemanticCost, memorySemanticDescription, type MemorySemantic, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ApiKeyPickerRow } from '../apiKeys/ApiKeyPickerRow';
import { PlainRow, SwitchRow } from '../dream/rows';
import { MachineRow } from '../machines/MachineRows';
import { TourAnchor } from '../tour/TourAnchor';

type Props = {
  server: Server;
  status: MemorySemantic;
  paused: boolean;
  busy: boolean;
  reviewing: boolean;
  onCancel: () => void;
  onAction: (enabled?: boolean, firstPrompt?: boolean) => void;
  onRefreshStatus: () => void;
};

export function SemanticSearch({ server, status, paused, busy, reviewing, onAction, onRefreshStatus, onCancel }: Props) {
  const description = [memorySemanticDescription(status)];
  if (status.first_prompt_supported === true) {
    description.push(m.memory_first_prompt_local());
    if (status.enabled) description.push(status.first_prompt ? m.memory_first_prompt_on() : m.memory_first_prompt_off());
  }
  return <>
    <ApiKeyPickerRow
      server={server}
      feature="memory_semantic"
      title={m.api_keys_semantic_key_label()}
      description={m.api_keys_semantic_key_hint()}
      noneLabel={m.api_keys_semantic_disabled()}
      disabled={busy}
      onChanged={onRefreshStatus}
    />
    <TourAnchor id="settings-memory-semantic">
      <PlainRow title={m.memory_semantic_title()} description={description.join('\n\n')} />
    </TourAnchor>
    {status.enabled ? <>
      {status.state !== 'ready' && status.state !== 'paused' && status.state !== 'suspended' ?
        <MachineRow title={m.memory_semantic_refresh()} action disabled={busy} onPress={() => onAction()} /> : null}
      <MachineRow title={m.memory_semantic_disable()} action disabled={busy} onPress={() => onAction(false)} />
    </> : reviewing ? <Review status={status} busy={busy} paused={paused} onAction={onAction} onCancel={onCancel} />
      : <MachineRow title={m.memory_semantic_review()} action disabled={busy} onPress={() => onAction()} />}
  </>;
}

// A escolha só vive enquanto esta confirmação está aberta.
function Review({ status, paused, busy, onAction, onCancel }: Omit<Props, 'reviewing' | 'server' | 'onRefreshStatus'>) {
  const [includeFirstPrompt, setIncludeFirstPrompt] = useState(false);
  const canEnable = !busy && !paused && status.available && status.state === 'off' && !!status.consent_id;
  return <>
    <PlainRow title={m.memory_semantic_review()}
      description={[m.memory_semantic_data(), m.memory_semantic_policy(), memorySemanticCost(status)].join('\n\n')} />
    {status.first_prompt_supported === true ? <TourAnchor id="settings-memory-first-prompt">
      <SwitchRow title={m.memory_first_prompt_title()} description={m.memory_first_prompt_hint()}
        value={includeFirstPrompt} disabled={!canEnable} onChange={setIncludeFirstPrompt} />
    </TourAnchor> : null}
    <MachineRow title={m.memory_semantic_confirm()} action disabled={!canEnable} onPress={() => onAction(true, includeFirstPrompt)} />
    <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={onCancel} />
  </>;
}
