import { useEffect, useMemo, useRef, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { MenuView } from '@react-native-menu/menu';
import { formatCountdown } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../ui/Icon';
import { menuOption } from '../ui/menuOption';
import { toast } from '../ui/Toast';
import { withAlpha } from '../features/config/colors';
import { useAudioClip } from './AudioChip';

export interface DictationAudio {
  id: string;
  /** Posição do ditado na mensagem: não muda quando outro sai. */
  number: number;
  uri: string;
  headers?: Record<string, string>;
  /** Sem ela (ditado antigo), a duração aparece quando o áudio carrega. */
  durationMs?: number;
}

export interface TextVersion {
  current: string;
  options: { value: string; label: string }[];
  busy: boolean;
  disabled: boolean;
  onPick: (value: string) => void;
}

export function AudioPill({ audio, numbered, active, disabled, card = false, onPlay, onStop, onRemove }: {
  audio: DictationAudio; numbered: boolean; active: boolean; disabled: boolean;
  /** Fundo de cartão, para aparecer sobre a bolha. */
  card?: boolean;
  onPlay: (id: string) => void; onStop: (id: string) => void;
  /** Sem ele (mensagem enviada), a pílula só toca. */
  onRemove?: (id: string) => void;
}) {
  const { theme } = useUnistyles();
  const { player, status, carregado, fim, alternar, blocked } = useAudioClip({ uri: audio.uri, headers: audio.headers, disabled });
  const name = m.native_media_section_audio({ n: audio.number });
  const stopped = useRef(() => {});
  stopped.current = () => onStop(audio.id);

  // Só um toca por vez: outro começou, este pausa.
  useEffect(() => { if (!active && carregado) player.pause(); }, [active, carregado, player]);
  const wasPlaying = useRef(false);
  useEffect(() => {
    // No iPhone, esperar a rede também sai como parado, e ele volta a tocar sozinho.
    if (!status.playing && status.isBuffering && !fim) return;
    if (wasPlaying.current && !status.playing) stopped.current();
    wasPlaying.current = status.playing;
  }, [status.playing, status.isBuffering, fim]);
  useEffect(() => {
    if (!status.error) return;
    stopped.current();
    toast.erro(`${name}: ${m.visor_nao_carregou()} (${status.error})`);
  }, [status.error, name]);

  // A linha some na confirmação e na edição da fila: o áudio para com ela.
  useEffect(() => () => stopped.current(), []);

  const total = status.duration > 0 ? status.duration : audio.durationMs === undefined ? null : audio.durationMs / 1000;
  const played = active && status.duration > 0 ? Math.min(100, (status.currentTime / status.duration) * 100) : 0;
  const text = total === null ? '' : formatCountdown(Math.round(total));
  return (
    <View style={styles.pillTouch}>
      <Pressable onPress={() => { if (!status.playing) onPlay(audio.id); alternar(); }} disabled={blocked} accessibilityRole="button"
        accessibilityLabel={status.playing ? m.anexos_pausar({ nome: name }) : m.anexos_tocar({ nome: name })}
        accessibilityValue={text ? { text } : undefined} accessibilityState={{ disabled: blocked, selected: active }} style={styles.play}>
        <View style={[styles.pill, card && { backgroundColor: theme.tokens.bg.surface }, active && { borderColor: theme.tokens.accent.base }]}>
          {active ? <View style={[styles.progress, { width: `${played}%`, backgroundColor: withAlpha(theme.tokens.accent.base, 0.2) }]} /> : null}
          <Icon name={status.playing ? 'Pause' : 'Play'} size={13} color={theme.tokens.accent.base} filled={!status.playing} />
          {numbered ? <Text style={[styles.number, { color: theme.tokens.text.muted }]}>{audio.number}</Text> : null}
          <Text style={[styles.duration, { color: theme.tokens.text.primary }]}>{text}</Text>
          {onRemove ? <View style={styles.removeSlot} /> : null}
        </View>
      </Pressable>
      {/* Por cima da ponta da pílula, com alvo de 44 pt: o desenho dela é menor que isso. */}
      {onRemove ? <Pressable onPress={() => { player.pause(); onRemove(audio.id); }} disabled={disabled} accessibilityRole="button"
        accessibilityLabel={m.dictation_remove_audio_n({ n: audio.number })} accessibilityState={{ disabled }} style={styles.remove}>
        <Icon name="X" size={13} color={theme.tokens.text.secondary} />
      </Pressable> : null}
    </View>
  );
}

function VersionMenu({ version, title }: { version: TextVersion; title: string }) {
  const { theme } = useUnistyles();
  const label = version.options.find((o) => o.value === version.current)?.label ?? '';
  const actions = useMemo(() => version.options.map((o) =>
    ({ ...menuOption(o.value, o.label, o.value === version.current), attributes: { disabled: version.disabled } })), [version.options, version.current, version.disabled]);
  return (
    <MenuView title={title} actions={actions}
      onPressAction={({ nativeEvent }) => { if (!version.disabled && nativeEvent.event !== version.current) version.onPick(nativeEvent.event); }}>
      {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
      <View accessible accessibilityRole="button" accessibilityLabel={`${title}: ${label}`}
        accessibilityState={{ disabled: version.disabled, busy: version.busy }} style={[styles.version, version.disabled && styles.off]}>
        {version.busy ? <ActivityIndicator size="small" color={theme.tokens.text.secondary} /> : null}
        <Text style={[styles.versionText, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{version.busy ? m.composer_ditado_trocando() : label}</Text>
        <Icon name="ChevronDown" size={13} color={theme.tokens.text.secondary} />
      </View>
    </MenuView>
  );
}

/** A linha dos ditados do campo: uma pílula por áudio, que rola para o lado, e a versão do texto à direita. */
export function DictationAudios({ audios, playing, disabled, version, versionNumber, onPlay, onStop, onRemove }: {
  audios: DictationAudio[]; playing: string | null; disabled: boolean;
  version: TextVersion | null;
  /** O ditado cuja versão o menu troca, quando há mais de um. */
  versionNumber: number | null;
  onPlay: (id: string) => void; onStop: (id: string) => void; onRemove: (id: string) => void;
}) {
  return (
    <View style={styles.row}>
      <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.strip} contentContainerStyle={styles.stripContent} keyboardShouldPersistTaps="handled">
        {audios.map((audio) => (
          <AudioPill key={audio.id} audio={audio} numbered={audios.length > 1} active={playing === audio.id} disabled={disabled}
            onPlay={onPlay} onStop={onStop} onRemove={onRemove} />
        ))}
      </ScrollView>
      {version ? <VersionMenu version={version} title={versionNumber === null ? m.composer_ditado_versao()
        : `${m.composer_ditado_versao()} · ${m.native_media_section_audio({ n: versionNumber })}`} /> : null}
    </View>
  );
}

function CardButton({ label, icon, tone = 'plain', onPress }: { label: string; icon?: IconName; tone?: 'plain' | 'danger' | 'ghost'; onPress: () => void }) {
  const { theme } = useUnistyles();
  const color = tone === 'danger' ? theme.tokens.status.error : tone === 'ghost' ? theme.tokens.text.secondary : theme.tokens.text.primary;
  const background = tone === 'danger' ? withAlpha(theme.tokens.status.error, 0.2) : tone === 'ghost' ? 'transparent' : theme.tokens.border.default;
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label} style={({ pressed }) => [styles.btnTouch, pressed && styles.off]}>
      <View style={[styles.btn, { backgroundColor: background }]}>
        {icon ? <Icon name={icon} size={13} color={color} /> : null}
        <Text style={[styles.btnText, { color }]}>{label}</Text>
      </View>
    </Pressable>
  );
}

/** Confirmação de tirar um ditado; o que sai e o que fica aparece marcado no campo. `text` nulo: não se localiza o trecho. */
export function DictationRemoveCard({ number, text, onRemove, onCancel }: {
  number: number | null; text: 'spoken' | 'typed' | null; onRemove: (withText: boolean) => void; onCancel: () => void;
}) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.card}>
      <Text style={[styles.cardTitle, { color: theme.tokens.text.primary }]} accessibilityRole="header">
        {number === null ? m.dictation_remove_audio() : m.dictation_remove_audio_n({ n: number })}
      </Text>
      <Text style={[styles.cardText, { color: theme.tokens.text.secondary }]} accessibilityLiveRegion="polite">
        {text === 'typed' ? m.dictation_remove_typed() : text === 'spoken' ? m.dictation_remove_spoken() : m.dictation_remove_text_stays()}
      </Text>
      <View style={styles.cardButtons}>
        {text ? <CardButton tone="danger" icon="Trash2" label={m.dictation_remove_both()} onPress={() => onRemove(true)} /> : null}
        <CardButton label={m.dictation_remove_audio_only()} onPress={() => onRemove(false)} />
        <CardButton tone="ghost" label={m.comum_cancelar()} onPress={onCancel} />
      </View>
    </View>
  );
}

/** Aviso com uma ação: parou no limite (Continuar) ou acabou de tirar (Desfazer). */
export function DictationNote({ children, icon, action, onPress }: { children: ReactNode; icon: IconName; action: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.note}>
      <Text style={[styles.cardText, styles.noteText, { color: theme.tokens.text.secondary }]} accessibilityLiveRegion="polite">{children}</Text>
      <CardButton icon={icon} label={action} onPress={onPress} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  strip: { flex: 1, minWidth: 0 },
  stripContent: { gap: theme.base.space[1.5] },
  pillTouch: { height: 44 },
  // O alvo do X cobre 44 pt da ponta: sobra o mesmo para tocar.
  play: { height: 44, minWidth: 88, justifyContent: 'center' },
  pill: { height: 34, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[2], overflow: 'hidden',
    borderRadius: theme.base.radius.full, borderWidth: 1, borderColor: 'transparent', backgroundColor: theme.tokens.fillSubtle },
  progress: { position: 'absolute', left: 0, top: 0, bottom: 0 },
  number: { fontSize: theme.base.text.xs },
  duration: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  removeSlot: { width: 18 },
  remove: { position: 'absolute', right: 0, top: 0, width: 44, height: 44, alignItems: 'flex-end', justifyContent: 'center', paddingRight: theme.base.space[3] },
  version: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[1.5] },
  versionText: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  off: { opacity: 0.5 },
  card: { gap: theme.base.space[1], borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    backgroundColor: theme.tokens.fillSubtle },
  cardTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold },
  cardText: { fontSize: theme.base.text.sm },
  cardButtons: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1.5] },
  btnTouch: { minHeight: 44, minWidth: 44, justifyContent: 'center' },
  btn: { minHeight: 32, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5],
    borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3] },
  btnText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  note: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.md, paddingLeft: theme.base.space[3],
    paddingRight: theme.base.space[2], backgroundColor: theme.tokens.fillSubtle },
  noteText: { flex: 1, paddingVertical: theme.base.space[2] },
}));
