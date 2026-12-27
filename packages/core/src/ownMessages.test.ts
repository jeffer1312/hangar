import { describe, expect, it } from 'vitest';
import { isOwnMessage } from './ownMessages';
import type { ChatEvent } from './types';

describe('isOwnMessage', () => {
  it('seleciona texto e imagem da pessoa e exclui recados e mensagens sem conteúdo', () => {
    const events: ChatEvent[] = [
      { id: 'first', kind: 'user_msg', text: 'Primeira pergunta' },
      { id: 'reply', kind: 'assistant_msg', text: 'Resposta' },
      { id: 'peer', kind: 'user_msg', text: '[de: outra-sessao] Recado' },
      { id: 'group', kind: 'user_msg', text: '[grupo: outra-sessao] Aviso' },
      { id: 'panel', kind: 'user_msg', text: '[painel: tarefa] Aviso' },
      { id: 'plugin', kind: 'user_msg', text: 'The demo plugin sent a message: Aviso' },
      { id: 'agent', kind: 'user_msg', text: '<subagent_notification>{"status":{"completed":"ok"}}</subagent_notification>' },
      { id: 'task', kind: 'user_msg', text: '<task-notification><task-id>worker</task-id></task-notification>' },
      { id: 'child', kind: 'user_msg', text: "Você é filha ligada de 'mae': sua resposta final volta sozinha ao pai; ela é o texto que chega ao pai. Revise o parser" },
      { id: 'queued-item', kind: 'user_msg', text: 'Aguardando entrega' },
      { id: 'held:item', kind: 'user_msg', text: 'Ainda na fila' },
      { id: 'gave-up', kind: 'user_msg', text: 'Não chegou', desistiu: true },
      { id: 'empty', kind: 'user_msg', text: '' },
      { id: 'image', kind: 'user_msg', text: '', image_count: 1 },
      { id: 'last', kind: 'user_msg', text: 'Última pergunta' },
    ];
    expect(events.filter(isOwnMessage).map(event => event.id)).toEqual(['first', 'image', 'last']);
  });
});
