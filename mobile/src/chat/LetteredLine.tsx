import { memo } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { hexParaRgb, type LetteredQuestion } from '@hangar/core';
import { useTourAnchor } from '../features/tour/TourAnchor';
import { superficie } from '../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';

// Botão de 40×36 com folga até 44×44; a folga lateral cabe no vão entre as letras.
const HIT = { top: 4, bottom: 4, left: 2, right: 2 };

/**
 * As letras de uma pergunta, logo abaixo dela; `picked` são as marcadas (`AC`). `prominent` (Aparência › Botões de resposta,
 * Destacado) tinge os botões com a cor de destaque e põe o rótulo "Responder:" antes. A miniatura da novidade desenha a mesma.
 */
export const LetteredLine = memo(function LetteredLine({ question, picked, onPick, prominent = true, tour = false }: {
  question: LetteredQuestion;
  picked?: string;
  onPick: (number: number | null, letter: string) => void;
  prominent?: boolean;
  /** Só a primeira linha da conversa leva a dica do tour. */
  tour?: boolean;
}) {
  const anchor = useTourAnchor(tour ? 'lettered-answers' : null);
  return <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false} style={styles.row}>
    {prominent ? <Text style={styles.label}>{m.mobile_lettered_reply_label()}</Text> : null}
    {question.letters.map((letter) => {
      const on = !!picked?.includes(letter);
      return <Pressable key={letter} onPress={() => onPick(question.number, letter)} hitSlop={HIT}
        accessibilityRole="button" accessibilityState={{ selected: on }}
        accessibilityLabel={m.native_lettered_answer({ choice: `${question.number ?? ''}${letter}` })}
        style={({ pressed }) => [styles.button, prominent && styles.prominent, on && styles.on, pressed && !on && styles.pressed]}>
        <Text style={[styles.letter, prominent && styles.letterProminent, on && styles.letterOn]}>{letter}</Text>
      </Pressable>;
    })}
  </View>;
});

/** "Enviar respostas" no fim da resposta, com a prévia do que sai do campo de mensagem. */
export const LetteredSend = memo(function LetteredSend({ preview, onSend, prominent = true, busy = false }: {
  preview: string;
  onSend: () => void;
  prominent?: boolean;
  busy?: boolean;
}) {
  return <View style={styles.send}>
    <Pressable onPress={onSend} disabled={busy} hitSlop={{ top: 4, bottom: 4 }} accessibilityRole="button"
      accessibilityState={{ busy }} accessibilityLabel={m.mobile_lettered_send()} accessibilityHint={preview}
      style={({ pressed }) => [styles.button, styles.sendButton, prominent && styles.on, pressed && (prominent ? styles.sendPressed : styles.subtlePressed)]}>
      <Text style={[styles.letter, prominent && styles.letterOn]}>{m.mobile_lettered_send()}</Text>
    </Pressable>
    <Text style={styles.preview} numberOfLines={2}>{preview}</Text>
  </View>;
});

const styles = StyleSheet.create((theme) => {
  const classic = theme.palette === 'classic';
  const rgb = hexParaRgb(theme.tokens.accent.base);
  const accent = (alpha: number) => (rgb ? `rgba(${rgb.join(',')},${alpha})` : theme.tokens.accent.dim);
  return {
    row: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
    label: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
    button: {
      minWidth: 40, height: 36, paddingHorizontal: theme.base.space[2], alignItems: 'center', justifyContent: 'center',
      borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: classic ? theme.tokens.border.strong : theme.tokens.border.default, backgroundColor: superficie(theme),
    },
    prominent: classic ? { backgroundColor: theme.selection, borderColor: theme.accentText }
      : { backgroundColor: accent(0.12), borderColor: accent(0.55) },
    on: { backgroundColor: theme.tokens.accent.base, borderColor: classic ? theme.accentText : theme.tokens.accent.base },
    pressed: { backgroundColor: theme.tokens.bg.hover },
    letter: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
    letterProminent: { color: theme.accentText },
    letterOn: { color: theme.ink.onAction },
    send: { gap: theme.base.space[1], alignItems: 'flex-start' },
    sendButton: { paddingHorizontal: theme.base.space[3] },
    sendPressed: classic ? { backgroundColor: theme.tokens.accent.press } : { opacity: 0.75 },
    subtlePressed: classic ? { backgroundColor: theme.tokens.bg.hover } : { opacity: 0.75 },
    preview: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
  };
});
