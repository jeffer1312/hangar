import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { Image } from 'expo-image';
import { VideoView, useVideoPlayer } from 'expo-video';
import { useReducedMotion } from 'react-native-reanimated';
import Svg, { Defs, LinearGradient, Path, Rect, Stop } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { create } from 'zustand';
import { ASSISTANT_VIDEO_URL, ASSISTANT_VIDEO_YOUTUBE, MEMORY_VIDEO_URL, MEMORY_VIDEO_YOUTUBE, type UpdateNewsVideo } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useOnScreen } from '../../ui/onScreen';
import { LightboxModal } from '../attachments/LightboxModal';
import { useAssistantVideoSeen, useMemoryVideoSeen } from '../privateMemory/memoryVideoSeen';
import { useVoiceAudioState } from '../voice/audioSession';

export const PLAY = 'M8 5.5v13l11-6.5z';
// Sobre o vídeo o texto e o play ficam brancos em qualquer tema, como no mock.
export const ON_PHOTO = '#ffffff';
export const SHADE = '#000000';

export interface PlayableVideo { url: string; title: string; duration: string; youtube?: string }

/** Visores abertos por qualquer cartão: com um só já param as prévias dos outros. Contados, para o fechamento de um não
 *  soltar a prévia por trás de outro. */
const useViewersOpen = create<{ open: number }>(() => ({ open: 0 }));

/** Abre um vídeo do site no visor de tela cheia, com som e sem Salvar/Compartilhar. O da Memória e o do Assistente levam
 *  o título deles e marcam o "Como funciona" visto: o cartão grande vira o botão depois que o aperto termina, como no mock. */
export function useVideoOpener(): { open: (video: PlayableVideo) => void; modal: ReactNode } {
  const markMemory = useMemoryVideoSeen((s) => s.markSeen);
  const markAssistant = useAssistantVideoSeen((s) => s.markSeen);
  const [video, setVideo] = useState<PlayableVideo | null>(null);
  const open = useCallback((next: PlayableVideo) => {
    const known = next.url === MEMORY_VIDEO_URL ? { title: m.memory_video_title(), youtube: MEMORY_VIDEO_YOUTUBE, mark: markMemory }
      : next.url === ASSISTANT_VIDEO_URL ? { title: m.assistant_video_title(), youtube: ASSISTANT_VIDEO_YOUTUBE, mark: markAssistant } : null;
    setVideo(known ? { ...next, title: known.title, youtube: known.youtube } : next);
    if (known) setTimeout(known.mark, 300);
  }, [markMemory, markAssistant]);
  useEffect(() => {
    if (!video) return;
    useViewersOpen.setState((s) => ({ open: s.open + 1 }));
    return () => useViewersOpen.setState((s) => ({ open: s.open - 1 }));
  }, [video]);
  const media = video ? { uri: video.url, filename: video.title, kind: 'video' as const, hideActions: true,
    details: m.update_news_video_details({ length: video.duration }),
    link: video.youtube ? { label: m.native_video_open_youtube(), url: video.youtube } : undefined } : null;
  return { open, modal: <LightboxModal media={media} onClose={() => setVideo(null)} /> };
}

/** A prévia do vídeo no lugar da animação do cartão: sem som, em laço, pausada fora da tela ou com o visor aberto; com
 *  "reduzir movimento" fica a capa com o play. O toque abre o vídeo com som. */
export function NewsVideo({ video, title }: { video: UpdateNewsVideo; title: string }) {
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const opener = useVideoOpener();
  const { ref, onLayout, visible } = useOnScreen();
  const player = useVideoPlayer(still ? null : video.preview, (p) => {
    p.muted = true;
    p.loop = true;
    // Sem som, a prévia não pode calar a música de quem está ouvindo.
    p.audioMixingMode = 'mixWithOthers';
  });
  const voice = useVoiceAudioState((s) => s.voiceActive);
  const viewer = useViewersOpen((s) => s.open > 0);
  const run = !still && visible && !viewer && !voice;
  useEffect(() => { if (run) player.play(); else player.pause(); }, [player, run]);
  const length = video.duration;
  return (
    <>
      <Pressable ref={ref} onLayout={onLayout} onPress={() => opener.open({ url: video.url, title, duration: length })}
        accessibilityRole="button" accessibilityLabel={m.update_news_video_watch_label({ title, length })}
        style={({ pressed }) => [styles.frame, pressed && !still && styles.pressed]}>
        <Image source={{ uri: video.poster }} style={StyleSheet.absoluteFill} contentFit="cover" accessible={false} />
        {/* Com o visor aberto a prévia sai: duas superfícies de vídeo na mesma janela do Android se misturam. */}
        {still || viewer ? null : <VideoView player={player} style={StyleSheet.absoluteFill} nativeControls={false} contentFit="cover"
          allowsPictureInPicture={false} pointerEvents="none" />}
        <Svg style={StyleSheet.absoluteFill} viewBox="0 0 100 100" preserveAspectRatio="none" pointerEvents="none">
          <Defs>
            <LinearGradient id="newsVideoShade" x1="0" y1="0" x2="0" y2="1">
              <Stop offset="0.5" stopColor={SHADE} stopOpacity={0} /><Stop offset="1" stopColor={SHADE} stopOpacity={0.6} />
            </LinearGradient>
          </Defs>
          <Rect x="0" y="0" width="100" height="100" fill="url(#newsVideoShade)" />
        </Svg>
        <View style={[StyleSheet.absoluteFill, styles.outline]} pointerEvents="none" />
        {still ? (
          <View style={[StyleSheet.absoluteFill, styles.center]} pointerEvents="none">
            <View style={styles.bigPlay}>
              <Svg width={20} height={20} viewBox="0 0 24 24" style={styles.bigPlayIcon}><Path d={PLAY} fill={ON_PHOTO} /></Svg>
            </View>
          </View>
        ) : (
          <View style={styles.mute} pointerEvents="none"><Icon name="VolumeX" size={13} color="rgba(255,255,255,0.85)" /></View>
        )}
        <View style={styles.watch} pointerEvents="none">
          <View style={[styles.dot, { backgroundColor: theme.tokens.accent.base }]}>
            <Svg width={11} height={11} viewBox="0 0 24 24" style={styles.dotIcon}><Path d={PLAY} fill={ON_PHOTO} /></Svg>
          </View>
          <Text style={styles.watchText}>{m.update_news_video_watch({ length })}</Text>
        </View>
      </Pressable>
      {opener.modal}
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  frame: { width: '100%', aspectRatio: 16 / 9, borderRadius: theme.base.radius.sm, overflow: 'hidden', backgroundColor: SHADE },
  pressed: { transform: [{ scale: 0.97 }] },
  outline: { borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: 'rgba(255,255,255,0.1)' },
  center: { alignItems: 'center', justifyContent: 'center' },
  bigPlay: { width: 46, height: 46, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: 'rgba(0,0,0,0.55)' },
  bigPlayIcon: { marginLeft: theme.base.space[0.5] },
  mute: { position: 'absolute', top: theme.base.space[2], right: theme.base.space[2], width: 24, height: 24, borderRadius: theme.base.radius.sm - 1,
    alignItems: 'center', justifyContent: 'center', backgroundColor: 'rgba(0,0,0,0.5)' },
  // O fio do mock é sombra, fora da caixa; a borda aqui fica dentro, e o recuo de 1 devolve a mesma altura.
  watch: { position: 'absolute', left: theme.base.space[2], bottom: theme.base.space[2], flexDirection: 'row', alignItems: 'center',
    gap: theme.base.space[1.5] + 1, borderRadius: theme.base.radius.full, borderWidth: 1, borderColor: 'rgba(255,255,255,0.12)',
    backgroundColor: 'rgba(0,0,0,0.6)', paddingVertical: theme.base.space[1] - 1, paddingLeft: theme.base.space[1] - 1,
    paddingRight: theme.base.space[2] + theme.base.space[0.5] - 1 },
  dot: { width: 22, height: 22, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  dotIcon: { marginLeft: 1 },
  watchText: { color: ON_PHOTO, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium, fontVariant: ['tabular-nums'] },
}));
