import { useEffect, useState } from 'react';
import { AccessibilityInfo, ActivityIndicator, Platform, Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../ui/Icon';
import { AudioPill, type DictationAudio } from './DictationAudios';

export type VoiceClip = Omit<DictationAudio, 'number'>;

/** A fala que não virou texto, numa linha: as pílulas e o que acontece com elas. `busy`: o que corre agora, no lugar de `label` e do
 *  repetir. `onUndo`: o último apagado ainda volta. */
export function VoiceAttachments({ voices, busy, label, disabled = false, retryDisabled = disabled, onRetry, onRemove, onUndo }: {
  voices: readonly VoiceClip[]; busy: string | null; label: string; disabled?: boolean; retryDisabled?: boolean;
  onRetry: () => void; onRemove: (id: string) => void; onUndo: (() => void) | null;
}) {
  const { theme } = useUnistyles();
  const [playing, setPlaying] = useState<string | null>(null);
  const shown = voices.length > 0 || busy !== null || onUndo !== null;
  const status = onUndo ? m.dictation_audio_deleted() : busy ?? label;
  // O iPhone não lê a região viva; no Android quem fala é ela.
  useEffect(() => { if (shown && Platform.OS === 'ios') AccessibilityInfo.announceForAccessibility(status); }, [shown, status]);
  if (!shown) return null;
  const spinning = busy !== null && !onUndo;
  return (
    <View style={styles.row}>
      {voices.length ? (
        <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.strip} contentContainerStyle={styles.stripContent} keyboardShouldPersistTaps="handled">
          {voices.map((voice, i) => (
            <AudioPill key={voice.id} audio={{ ...voice, number: i + 1 }} numbered={voices.length > 1} active={playing === voice.id} disabled={disabled}
              onPlay={setPlaying} onStop={(id) => setPlaying((current) => (current === id ? null : current))} onRemove={onRemove} />
          ))}
        </ScrollView>
      ) : null}
      {spinning ? <ActivityIndicator size="small" color={theme.tokens.accent.base} /> : null}
      <Text style={[styles.status, !voices.length && styles.alone, { color: theme.tokens.text.secondary }]} numberOfLines={2} accessibilityLiveRegion="polite">
        {status}
      </Text>
      {onUndo ? (
        <Pressable onPress={onUndo} accessibilityRole="button" style={styles.action}>
          <Text style={[styles.undo, { color: theme.tokens.accent.base }]}>{m.comum_desfazer()}</Text>
        </Pressable>
      ) : busy === null ? (
        <Pressable onPress={onRetry} disabled={retryDisabled} accessibilityRole="button" accessibilityLabel={m.composer_transcrever_de_novo()}
          accessibilityState={{ disabled: retryDisabled }} style={[styles.action, retryDisabled && styles.off]}>
          <Icon name="RotateCcw" size={16} color={theme.tokens.accent.base} />
        </Pressable>
      ) : null}
    </View>
  );
}

/** O áudio na mensagem enviada: a mesma pílula, sem o X. */
export function VoiceMessageClip({ clip }: { clip: VoiceClip }) {
  const [active, setActive] = useState(false);
  return <AudioPill card audio={{ ...clip, number: 1 }} numbered={false} active={active} disabled={false}
    onPlay={() => setActive(true)} onStop={() => setActive(false)} />;
}

const styles = StyleSheet.create((theme) => ({
  row: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  // Com letra grande, quem cede é o texto ao lado, em duas linhas: a pílula não some.
  strip: { flex: 1, minWidth: 120 },
  stripContent: { gap: theme.base.space[1.5] },
  status: { flexShrink: 1, fontSize: theme.base.text.sm },
  alone: { flex: 1, paddingLeft: theme.base.space[1] },
  action: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  undo: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  off: { opacity: 0.5 },
}));
