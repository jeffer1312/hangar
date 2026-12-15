import { memorySemanticDescription, type MemorySemantic } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { PlainRow } from '../dream/rows';
import { MachineRow } from '../machines/MachineRows';
import { TourAnchor } from '../tour/TourAnchor';

type Props = {
  status: MemorySemantic;
  busy: boolean;
  onRefresh: () => void;
};

/** Só o estado deste projeto: a escolha da busca vale para todos e fica nas configurações da memória. */
export function SemanticSearch({ status, busy, onRefresh }: Props) {
  const preparing = status.enabled && status.state !== 'ready' && status.state !== 'paused' && status.state !== 'suspended';
  return <>
    <TourAnchor id="settings-memory-semantic">
      <PlainRow title={m.memory_semantic_title()}
        description={[memorySemanticDescription(status), m.memory_semantic_where()].join('\n\n')} />
    </TourAnchor>
    {preparing ? <MachineRow title={m.memory_semantic_refresh()} action disabled={busy} onPress={onRefresh} /> : null}
  </>;
}
