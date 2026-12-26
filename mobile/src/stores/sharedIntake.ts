import { create } from 'zustand';
import { joinDrafts } from './drafts';
import type { PickedAttachment } from '../ui/attachmentPicker';

/** O que veio do Compartilhar do sistema, com os arquivos já copiados para a pasta do app. */
export type SharedContent = { files: PickedAttachment[]; text: string };

/** Destino da conversa que ainda não existe. */
export const NEW_CONVERSATION = 'new';
export const sharedKey = (serverId: string, name: string) => `${serverId}::${name}`;

// Só em memória: quem está no campo de destino recolhe na hora e grava no rascunho.
export const useSharedIntake = create<{ waiting: Record<string, SharedContent> }>(() => ({ waiting: {} }));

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
