import { useState } from 'react';
import { Text, View } from 'react-native';
import { Image } from 'expo-image';
import Svg, { Defs, LinearGradient, Path, Rect, Stop } from 'react-native-svg';
import { StyleSheet } from 'react-native-unistyles';
import { MEMORY_VIDEO_LENGTH, MEMORY_VIDEO_POSTER, MEMORY_VIDEO_URL } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Tap, usePalette } from '../assistant/AssistantPageParts';
import { ON_PHOTO, PLAY, SHADE, useVideoOpener } from '../updates/NewsVideo';
import { useMemoryVideoSeen } from './memoryVideoSeen';

/** Um vídeo de "Como funciona": os arquivos, a duração, os textos e se já foi aberto neste aparelho. */
export interface TutorialClip {
  url: string; poster: string; length: string; seen: boolean;
  title: () => string; caption: () => string; pill: () => string;
  label: (inputs: { length: string }) => string; pillLabel: (inputs: { length: string }) => string;
}

/** O vídeo do "Como funciona": cartão grande até a primeira abertura neste aparelho, depois o botão compacto. Os dois
 *  abrem o vídeo no visor do app, o mesmo da novidade que o anuncia. */
export function TutorialVideo({ clip }: { clip: TutorialClip }) {
  const opener = useVideoOpener();
  const open = () => opener.open({ url: clip.url, title: clip.title(), duration: clip.length });
  return <>
    {clip.seen ? <VideoPill clip={clip} onPress={open} /> : <VideoCard clip={clip} onPress={open} />}
    {opener.modal}
  </>;
}

export function MemoryVideo() {
  const seen = useMemoryVideoSeen((s) => s.seen);
  return <TutorialVideo clip={{ url: MEMORY_VIDEO_URL, poster: MEMORY_VIDEO_POSTER, length: MEMORY_VIDEO_LENGTH, seen,
    title: m.memory_video_title, caption: m.mobile_memory_video_caption, pill: m.mobile_memory_video_pill,
    label: m.mobile_memory_video_label, pillLabel: m.mobile_memory_video_pill_label }} />;
}

function VideoCard({ clip, onPress }: { clip: TutorialClip; onPress: () => void }) {
  const { length } = clip;
  const p = usePalette();
  // Sem a miniatura, fica o fundo em degradê do destaque.
  const [failed, setFailed] = useState(false);
  return (
    <Tap onPress={onPress} label={clip.label({ length })} style={styles.card}>
      <View style={[styles.frame, { borderColor: p.line2 }]}>
        <Svg style={StyleSheet.absoluteFill} viewBox="0 0 100 100" preserveAspectRatio="none">
          <Defs>
            <LinearGradient id="memoryVideoBase" x1="0" y1="0" x2="1" y2="1">
              <Stop offset="0" stopColor={p.s3} /><Stop offset="1" stopColor={p.s2} />
            </LinearGradient>
            <LinearGradient id="memoryVideoTint" x1="0" y1="0" x2="1" y2="1">
              <Stop offset="0" stopColor={p.acc} stopOpacity={0.35} /><Stop offset="1" stopColor={p.acc} stopOpacity={0} />
            </LinearGradient>
          </Defs>
          <Rect x="0" y="0" width="100" height="100" fill="url(#memoryVideoBase)" />
          <Rect x="0" y="0" width="100" height="100" fill="url(#memoryVideoTint)" />
        </Svg>
        {failed ? null : <Image key={clip.poster} source={{ uri: clip.poster }} style={StyleSheet.absoluteFill} contentFit="cover"
          onError={(e) => { console.warn('video poster not loaded', clip.poster, e.error); setFailed(true); }} accessible={false} />}
        <View style={[StyleSheet.absoluteFill, styles.outline]} pointerEvents="none" />
        <View style={[StyleSheet.absoluteFill, styles.center]} pointerEvents="none">
          <View style={styles.play}>
            <Svg width={20} height={20} viewBox="0 0 24 24" style={styles.playIcon}><Path d={PLAY} fill={ON_PHOTO} /></Svg>
          </View>
        </View>
        <View style={styles.cap} pointerEvents="none">
          <Svg style={StyleSheet.absoluteFill} viewBox="0 0 100 100" preserveAspectRatio="none">
            <Defs>
              <LinearGradient id="memoryVideoCap" x1="0" y1="0" x2="0" y2="1">
                <Stop offset="0" stopColor={SHADE} stopOpacity={0} /><Stop offset="1" stopColor={SHADE} stopOpacity={0.72} />
              </LinearGradient>
            </Defs>
            <Rect x="0" y="0" width="100" height="100" fill="url(#memoryVideoCap)" />
          </Svg>
          <Text style={[styles.capText, styles.capTitle]} numberOfLines={1}>{clip.caption()}</Text>
          <Text style={styles.capText}>{length}</Text>
        </View>
      </View>
    </Tap>
  );
}

function VideoPill({ clip, onPress }: { clip: TutorialClip; onPress: () => void }) {
  const p = usePalette();
  const { length } = clip;
  return (
    <View style={styles.pillRow}>
      <Tap onPress={onPress} label={clip.pillLabel({ length })} hitSlop={5}
        style={[styles.pill, { backgroundColor: p.s2, borderColor: p.line2 }]}>
        <View style={[styles.pillDot, { backgroundColor: p.acc }]}>
          <Svg width={11} height={11} viewBox="0 0 24 24" style={styles.pillIcon}><Path d={PLAY} fill={p.onAcc} /></Svg>
        </View>
        <Text style={[styles.pillText, { color: p.ink }]}>{clip.pill()}</Text>
        <Text style={[styles.pillText, styles.tabular, { color: p.ter }]}>{length}</Text>
      </Tap>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  card: { aspectRatio: 16 / 9, borderRadius: theme.base.radius.md, marginBottom: theme.base.space[2] + theme.base.space[0.5],
    shadowColor: SHADE, shadowOpacity: 0.6, shadowRadius: 10, shadowOffset: { width: 0, height: 8 } },
  frame: { flex: 1, borderRadius: theme.base.radius.md, borderWidth: 1, overflow: 'hidden' },
  outline: { borderRadius: theme.base.radius.md, borderWidth: 1, borderColor: 'rgba(255,255,255,0.1)' },
  center: { alignItems: 'center', justifyContent: 'center' },
  play: { width: 46, height: 46, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: 'rgba(0,0,0,0.55)' },
  playIcon: { marginLeft: theme.base.space[0.5] },
  cap: { position: 'absolute', left: 0, right: 0, bottom: 0, flexDirection: 'row', justifyContent: 'space-between', gap: theme.base.space[2],
    paddingTop: theme.base.space[4] + theme.base.space[0.5], paddingHorizontal: theme.base.space[2] + theme.base.space[0.5], paddingBottom: theme.base.space[2] },
  capText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium, color: ON_PHOTO, fontVariant: ['tabular-nums'] },
  capTitle: { flexShrink: 1 },
  pillRow: { flexDirection: 'row', marginBottom: theme.base.space[2] + theme.base.space[0.5] },
  // O fio do mock é sombra, fora da caixa; a borda aqui fica dentro, e o recuo de 1 devolve a mesma altura.
  pill: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.full, borderWidth: 1,
    paddingVertical: theme.base.space[1.5] - 1, paddingLeft: theme.base.space[1.5] - 1, paddingRight: theme.base.space[3] - 1 },
  pillDot: { width: 22, height: 22, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  pillIcon: { marginLeft: 1 },
  pillText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  tabular: { fontVariant: ['tabular-nums'] },
}));
