import { useEffect, useState } from 'react';
import { ScrollView } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { PastedFile } from '@mattermost/react-native-paste-input';
import { formataErro } from '@hangar/core';
import { removeDraftAttachment, retainDraftAttachment } from '../../chat/draftAttachments';
import { holdRestart } from '../../net/restartHold';
import { withoutUpload } from '../../stores/drafts';
import { AttachmentPreview } from '../../ui/AttachmentPreview';
import { fromPastedFile, readClipboard, type PickedAttachment } from '../../ui/attachmentPicker';
import * as m from '@hangar/core/src/paraglide/messages';

/** Os anexos de um compositor, com as cópias em andamento: podem morar acima dele, que remonta (a troca de máquina da criação). */
export type AttachmentSlot = {
  attachments: PickedAttachment[];
  copies: Promise<void>;
  copying: number;
  error: string;
  // Sobe a cada limpeza do campo: a cópia que termina depois dela não volta ao campo vazio.
  generation: number;
  listeners: Set<() => void>;
};
export function createAttachmentSlot(): AttachmentSlot {
  return { attachments: [], copies: Promise.resolve(), copying: 0, error: '', generation: 0, listeners: new Set() };
}
export function updateSlot(slot: AttachmentSlot, next: Partial<Omit<AttachmentSlot, 'listeners' | 'copies'>>): void {
  Object.assign(slot, next);
  holdRestart(slot, slot.attachments.length > 0 || slot.copying > 0);
  for (const listener of slot.listeners) listener();
}

// Sem a cópia do app sobra só um arquivo órfão; nada que a pessoa escreveu se perde.
export function dropCopy(uri: string): void {
  try { removeDraftAttachment(uri); } catch { /* sem perda de dado */ }
}

/**
 * Os anexos de um compositor sem sessão. Cada escolha vira uma cópia na pasta do app: o arquivo temporário do seletor
 * pode sumir antes do Enviar. `limit` recusa a escolha além do teto; `isHeld` diz qual cópia ainda é de outro dono e
 * não pode ser apagada ao remover.
 */
export function useComposerAttachments(slot: AttachmentSlot, opts: {
  limit?: { max: number; error: () => string }; isHeld?: (uri: string) => boolean;
} = {}) {
  const [attachments, setAttachments] = useState<PickedAttachment[]>(slot.attachments);
  const [copying, setCopying] = useState(slot.copying);
  const [error, setError] = useState('');
  useEffect(() => {
    const sync = () => {
      setAttachments(slot.attachments);
      setCopying(slot.copying);
      if (slot.error) { setError(slot.error); slot.error = ''; }
    };
    slot.listeners.add(sync);
    sync();
    return () => { slot.listeners.delete(sync); };
  }, [slot]);

  const adopt = async (picked: PickedAttachment, generation: number) => {
    let kept: PickedAttachment;
    try {
      kept = await retainDraftAttachment(withoutUpload(picked));
    } catch (e) {
      if (slot.generation === generation) updateSlot(slot, { error: e instanceof Error && e.message ? e.message : m.board_falha_upload() });
      return;
    }
    if (slot.generation !== generation) { dropCopy(kept.uri); return; }
    if (!slot.attachments.some((a) => a.uri === kept.uri)) updateSlot(slot, { attachments: [...slot.attachments, { ...kept, size: picked.size }] });
  };

  // Uma cópia de cada vez: a lista e a mensagem seguem a ordem da escolha, e o Enviar espera a última.
  const pick = (picked: PickedAttachment) => {
    const limit = opts.limit;
    if (limit && slot.attachments.length + slot.copying >= limit.max) { setError(limit.error()); return; }
    setError('');
    const generation = slot.generation;
    updateSlot(slot, { copying: slot.copying + 1 });
    // Uma falha fora da cópia não pode parar a fila: as escolhas seguintes seguem.
    slot.copies = slot.copies.then(() => adopt(picked, generation)).catch((e: unknown) => console.warn('attachment_copy_failed', e))
      .finally(() => updateSlot(slot, { copying: Math.max(0, slot.copying - 1) }));
  };

  const remove = (uri: string) => {
    if (!opts.isHeld?.(uri)) dropCopy(uri);
    updateSlot(slot, { attachments: slot.attachments.filter((a) => a.uri !== uri) });
  };

  /** O `onPaste` do campo: arquivos colados viram anexos. */
  const paste = (files: PastedFile[], pasteError: string | null) => {
    if (pasteError) { setError(formataErro(pasteError) ?? pasteError); return; }
    for (const f of files) pick(fromPastedFile(f));
  };

  /** O Colar da folha do +: imagem vira anexo, texto vai para `onText`. */
  const pasteClipboard = (onText: (text: string) => void) => {
    readClipboard()
      .then((pasted) => {
        if (pasted && typeof pasted !== 'string') pick(pasted);
        else if (pasted) onText(pasted);
        else setError(m.composer_colar_vazio());
      })
      .catch((e: unknown) => setError(e instanceof Error && e.message ? e.message : m.composer_colar_falhou()));
  };

  return { attachments, copying, error, setError, pick, remove, paste, pasteClipboard };
}

/** Os anexos à espera do Enviar, acima do campo: um ocupa a largura, vários rolam de lado. */
export function AttachmentStrip({ attachments, onRemove, disabled }: {
  attachments: readonly PickedAttachment[]; onRemove: (uri: string) => void; disabled?: boolean;
}) {
  if (attachments.length === 1) return <AttachmentPreview attachment={attachments[0]} onRemove={() => onRemove(attachments[0].uri)} disabled={disabled} />;
  if (!attachments.length) return null;
  return <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.strip}>
    {attachments.map((a) => <AttachmentPreview key={a.uri} attachment={a} onRemove={() => onRemove(a.uri)} disabled={disabled} style={styles.tile} />)}
  </ScrollView>;
}

const styles = StyleSheet.create((theme) => ({
  strip: { gap: theme.base.space[2] },
  tile: { width: 220 },
}));
