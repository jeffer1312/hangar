import type { ReactNode } from 'react';
import { dictationParts, estilosDitado, relimparDitado, type DictationSegment, type DictationTarget, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { dictationOrganizing, type DictatedText } from '../stores/drafts';
import { withAlpha } from '../features/config/colors';
import type { FieldMark } from './ComposerField';
import { DictationAudios, DictationNote, DictationRemoveCard, type DictationAudio } from './DictationAudios';

// Os ditados que estão no texto do campo: a linha de áudios, a versão do texto e a retirada, na conversa e na nova conversa.

type Dictation = NonNullable<DictatedText['dictations']>[number];

const VERSION_KEYS = ['cru', 'limpar', 'prosa', 'briefing'];
const versionOptions = () => [{ value: 'cru', label: m.composer_ditado_cru() },
  ...estilosDitado().map((e) => ({ value: e.valor as string, label: e.rotulo }))];

/** Refaz o texto do ditado a partir do cru. `text` vazio: o servidor não devolveu nada. */
export async function makeDictationVersion(raw: string, version: string, server: Server, target?: DictationTarget) {
  const r = await relimparDitado(raw, version, server, target);
  // A limpeza pode desistir e devolver o cru: marca o que o servidor aplicou, não o botão.
  return { text: r.text.trim(), applied: r.estilo_aplicado && VERSION_KEYS.includes(r.estilo_aplicado) ? r.estilo_aplicado : version, aviso: r.aviso ?? '' };
}

/** O ditado cuja versão o menu troca: o último ouvido; sem nenhum ouvido, o último do campo. */
export function switchableDictation(segments: readonly DictationSegment[], dictations: DictatedText['dictations'], heard: string | null): Dictation | null {
  const target = segments.find((s) => s.id === heard) ?? segments[segments.length - 1];
  const info = target && dictations?.find((d) => d.id === target.id);
  return info?.raw ? info : null;
}

/** O trecho do áudio que toca, ou o que sai (riscado) e o que fica (digitado) ao tirar um. */
export function dictationMarks(text: string, segments: readonly DictationSegment[], removing: string | null, playing: string | null,
  { status, accent }: { status: { error: string; success: string }; accent: { base: string } }): FieldMark[] | null {
  const leaving = segments.find((s) => s.id === removing);
  if (leaving) {
    const gone = { backgroundColor: withAlpha(status.error, 0.2), color: status.error, textDecorationLine: 'line-through' as const };
    const stays = { backgroundColor: withAlpha(status.success, 0.2), color: status.success };
    return dictationParts(text, leaving).map((part) => ({ text: part.text,
      style: part.kind === 'spoken' ? gone : part.kind === 'typed' ? stays : undefined }));
  }
  const sounding = segments.find((s) => s.id === playing);
  if (!sounding) return null;
  return [{ text: text.slice(0, sounding.start) }, { text: text.slice(sounding.start, sounding.end), style: { backgroundColor: withAlpha(accent.base, 0.24) } },
    { text: text.slice(sounding.end) }].filter((part) => part.text);
}

export function FieldDictations({ audios, segments, switchable, playing, onPlay, onStop, removing, onRemoving, onRemove, removed, onUndo, revising, disabled, onVersion, children }: {
  audios: DictationAudio[]; segments: readonly DictationSegment[]; switchable: Dictation | null;
  playing: string | null; onPlay: (id: string) => void; onStop: (id: string) => void;
  removing: string | null; onRemoving: (id: string | null) => void; onRemove: (id: string, withText: boolean, number: number | null) => void;
  /** O que acabou de sair e ainda volta. */
  removed: { number: number | null; withText: boolean } | null; onUndo: () => void;
  /** Uma versão está sendo feita. */
  revising: boolean; disabled: boolean; onVersion: (id: string, version: string) => void;
  /** Aviso entre a retirada e a linha. */
  children?: ReactNode;
}) {
  const numberShown = (id: string) => (audios.length > 1 ? audios.find((a) => a.id === id)?.number ?? null : null);
  const leaving = segments.find((s) => s.id === removing);
  const busy = revising || (!!switchable && dictationOrganizing(switchable.id));
  return (
    <>
      {removing !== null ? (
        <DictationRemoveCard number={numberShown(removing)} text={!leaving ? null : leaving.typed.length ? 'typed' : 'spoken'}
          onRemove={(withText) => onRemove(removing, withText, numberShown(removing))} onCancel={() => onRemoving(null)} />
      ) : null}
      {removed ? (
        <DictationNote icon="Undo2" action={m.comum_desfazer()} onPress={onUndo}>
          {removed.number === null ? (removed.withText ? m.dictation_removed_both() : m.dictation_removed_audio())
            : removed.withText ? m.dictation_removed_both_n({ n: removed.number }) : m.dictation_removed_audio_n({ n: removed.number })}
        </DictationNote>
      ) : null}
      {children}
      {(audios.length > 0 || switchable) && removing === null ? (
        <DictationAudios audios={audios} playing={playing} disabled={disabled} onRemove={onRemoving} onPlay={onPlay} onStop={onStop}
          versionNumber={switchable ? numberShown(switchable.id) : null}
          version={switchable ? { current: switchable.applied, options: versionOptions(), busy, disabled: busy || disabled,
            onPick: (version) => onVersion(switchable.id, version) } : null} />
      ) : null}
    </>
  );
}
