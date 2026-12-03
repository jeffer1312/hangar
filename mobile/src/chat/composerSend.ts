import { create } from 'zustand';

/** O campo de mensagem aberto de uma conversa: o texto dele e o Enviar dele, que devolve se a mensagem saiu. */
export interface ComposerSend { text: string; send: () => Promise<boolean> }

/** Por `serverId::nome`: o "Enviar respostas" das letras manda pelo mesmo caminho do botão Enviar do campo. */
export const useComposerSend = create<Partial<Record<string, ComposerSend>>>(() => ({}));
