import { memorySemanticCost, memorySemanticDescription, type MemorySemantic } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { PlainRow } from '../dream/rows';
import { MachineRow } from '../machines/MachineRows';
import { TourAnchor } from '../tour/TourAnchor';

type Props = {
  status: MemorySemantic;
  paused: boolean;
  busy: boolean;
  reviewing: boolean;
  onCancel: () => void;
  onAction: (enabled?: boolean) => void;
};

export function SemanticSearch({ status, paused, busy, reviewing, onAction, onCancel }: Props) {
  const canEnable = !busy && !paused && status.available && status.state === 'off' && !!status.consent_id;
  return <>
    <TourAnchor id="settings-memory-semantic">
      <PlainRow title={m.memory_semantic_title()} description={memorySemanticDescription(status)} />
    </TourAnchor>
    {status.enabled ? <>
      {status.state !== 'ready' && status.state !== 'paused' && status.state !== 'suspended' ?
        <MachineRow title={m.memory_semantic_refresh()} action disabled={busy} onPress={() => onAction()} /> : null}
      <MachineRow title={m.memory_semantic_disable()} action disabled={busy} onPress={() => onAction(false)} />
    </> : reviewing ? <>
      <PlainRow title={m.memory_semantic_review()}
        description={[m.memory_semantic_data(), m.memory_semantic_policy(), memorySemanticCost(status)].join('\n\n')} />
      <MachineRow title={m.memory_semantic_confirm()} action disabled={!canEnable} onPress={() => onAction(true)} />
      <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={onCancel} />
    </> : <MachineRow title={m.memory_semantic_review()} action disabled={busy} onPress={() => onAction()} />}
  </>;
}
