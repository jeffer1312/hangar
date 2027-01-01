import { create } from 'zustand';
import { errorText, type AssistantMessage, type Server } from '@hangar/core';
import { haptic } from '../../ui/haptics';
import { undoLookChange } from './look';
import { errorCode, errorStatus } from './model';

/** `refused`: algo mudou depois. `lost`: ficou sem resposta, e pode ter desfeito. */
type UndoState = 'busy' | 'done' | 'refused' | { error: string; lost: boolean };
/** O que se pediu de cada Desfazer: o da conversa e o do balão são o mesmo. */
export const useLookUndos = create<Record<string, UndoState>>(() => ({}));
export const lookUndoKey = (serverId: string, id: string) => `${serverId}:${id}`;

/** O Desfazer de cada mensagem: na última que traz o da aparência de agora (`current`), e nas que já tiveram um pedido daqui. */
export function messageUndos(serverId: string, messages: readonly AssistantMessage[], current: string | null, asked: Readonly<Record<string, UndoState>>): Map<string, string> {
  const undos = new Map<string, string>();
  const seen = new Set<string>();
  for (const { id, look_undo: undo } of [...messages].reverse()) {
    if (!undo || seen.has(undo)) continue;
    seen.add(undo);
    const state = asked[lookUndoKey(serverId, undo)];
    if (undo === current || typeof state === 'string' || state?.lost) undos.set(id, undo);
  }
  return undos;
}

export function undoLook(server: Server, id: string): void {
  const key = lookUndoKey(server.id, id);
  const set = (state: UndoState) => useLookUndos.setState({ [key]: state });
  const before = useLookUndos.getState()[key];
  if (before === 'busy' || before === 'done') return;
  const lost = typeof before === 'object' && before.lost;
  set('busy');
  undoLookChange(server, id).then(() => { haptic.success(); set('done'); }, (e: unknown) => {
    const gone = errorCode(e) === 'look_changed' || errorCode(e) === 'look_undo_missing';
    // O pedido de antes, sem resposta, já tinha desfeito.
    if (gone && lost) { haptic.success(); set('done'); return; }
    haptic.error();
    set(gone ? 'refused' : { error: errorText(e), lost: lost || errorStatus(e) === undefined });
  });
}
