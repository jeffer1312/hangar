import { attachmentCaption, normalizeWhitespace, stripPlanPrefix } from './covers';
import type { ChatEvent } from './types';

export function userMessages(events: ChatEvent[]): { id: string; text: string }[] {
  return events.flatMap((e) => e.kind === 'user_msg' && e.text ? [{ id: e.id, text: e.text }] : []);
}

/**
 * O eco local sai quando o transcript traz a mensagem: inteira, pela legenda (sem o "📎 imagem: <path>") ou por uma linha.
 * `afterId` é o último `user_msg` do transcript visto no envio: o trecho de várias linhas só confirma em mensagem que chegou depois dele.
 * Ausente da lista, a janela já cortou o começo e tudo o que sobrou é mais novo.
 */
export function pendingEchoDelivered(userMsgs: { id: string; text: string }[]): (sent: string, afterId?: string) => boolean {
  const forms = new Set<string>();
  const normalized = new Map<string, number>();
  const blocks: { at: number; text: string }[] = [];
  const position = new Map<string, number>();
  const addForms = (raw: string, at: number, whole = true) => {
    const t = raw.trim();
    if (!t) return;
    // A forma inteira de várias linhas tirada do `/plan` não tem posição: só o bloco, que respeita o `afterId`, a confirma.
    if (whole || !t.includes('\n')) {
      forms.add(t);
      const caption = attachmentCaption(t);
      if (caption) forms.add(caption);
    }
    if (!t.startsWith('/')) normalized.set(normalizeWhitespace(t), at);
    for (const line of t.split('\n')) {
      const trimmed = line.trim();
      if (trimmed) forms.add(trimmed);
    }
    if (t.includes('\n')) blocks.push({ at, text: `\n${t}\n` });
  };
  userMsgs.forEach(({ id, text }, at) => {
    position.set(id, at);
    addForms(text, at);
    // O `agy` no modo plano grava a mensagem como `/plan <texto>`.
    const stripped = stripPlanPrefix(text);
    if (stripped) addForms(stripped, at, false);
  });
  return (sent, afterId) => {
    const s = sent.trim();
    if (!s) return false;
    const cap = attachmentCaption(sent);
    if (forms.has(s) || (!!cap && forms.has(cap))) return true;
    const spaced = s.startsWith('/') ? undefined : normalized.get(normalizeWhitespace(s));
    if (spaced !== undefined && !s.includes('\n')) return true;
    if (!s.includes('\n')) return false;
    // Mensagens que chegam no meio do turno o Claude grava num `user` só, separadas por quebra de linha.
    const from = afterId === undefined ? -1 : position.get(afterId) ?? -1;
    if (spaced !== undefined && spaced > from) return true;
    return blocks.some((b) => b.at > from && b.text.includes(`\n${s}\n`));
  };
}
