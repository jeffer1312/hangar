import { create } from 'zustand';
import { joinDrafts } from './drafts';
import { prefs } from './prefs';
import type { PickedAttachment } from '../ui/attachmentPicker';

/** O que veio do Compartilhar do sistema, com os arquivos já copiados para a pasta do app. */
export type SharedContent = { files: PickedAttachment[]; text: string };

/** Destino da conversa que ainda não existe. */
export const NEW_CONVERSATION = 'new';
export const sharedKey = (serverId: string, name: string) => `${serverId}::${name}`;

type Waiting = Record<string, SharedContent>;
const KEY = 'sharedIntake.v1';

function readWaiting(): Waiting {
  try { return JSON.parse(prefs.getString(KEY) ?? '{}') as Waiting; } catch (e) {
    console.warn('shared_intake_unreadable', e);
    return {};
  }
}

// No aparelho: o destino pode não estar aberto, e o app pode fechar antes de a pessoa chegar nele.
export const useSharedIntake = create<{ waiting: Waiting }>(() => ({ waiting: readWaiting() }));
useSharedIntake.subscribe(({ waiting }) => {
  try { prefs.set(KEY, JSON.stringify(waiting)); } catch (e) { console.warn('shared_intake_not_saved', e); }
});

export function deliverShared(key: string, content: SharedContent): void {
  useSharedIntake.setState(({ waiting }) => {
    const held = waiting[key];
    return { waiting: { ...waiting, [key]: held
      ? { files: [...held.files, ...content.files], text: joinDrafts(held.text, content.text) } : content } };
  });
}

export function clearShared(key: string): void {
  useSharedIntake.setState(({ waiting }) => {
    const { [key]: _taken, ...rest } = waiting;
    return { waiting: rest };
  });
}
