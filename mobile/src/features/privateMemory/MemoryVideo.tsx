import { useState } from 'react';
import { Linking, Text, View } from 'react-native';
import { Image } from 'expo-image';
import Svg, { Defs, LinearGradient, Path, Rect, Stop } from 'react-native-svg';
import { StyleSheet } from 'react-native-unistyles';
import { MEMORY_VIDEO_LENGTH, MEMORY_VIDEO_THUMBNAIL, MEMORY_VIDEO_URL } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { Tap, usePalette } from '../assistant/AssistantPageParts';
import { useMemoryVideoSeen } from './memoryVideoSeen';

const PLAY = 'M8 5.5v13l11-6.5z';
// Sobre a foto do vídeo o texto e o play ficam brancos em qualquer tema, como no mock.
const ON_PHOTO = '#ffffff';
const SHADE = '#000000';
const length = MEMORY_VIDEO_LENGTH;

/** O vídeo do "Como funciona": cartão grande até a primeira abertura neste aparelho, depois o botão compacto. */
export function MemoryVideo() {
  const seen = useMemoryVideoSeen((s) => s.seen);
  const markSeen = useMemoryVideoSeen((s) => s.markSeen);
  const open = () => {
    Linking.openURL(MEMORY_VIDEO_URL)
      // Como no mock, o cartão vira botão depois que o aperto termina.
      .then(() => { setTimeout(markSeen, 300); })
      .catch(() => toast.erro(m.mobile_memory_video_open_failed()));
  };
  return seen ? <VideoPill onPress={open} /> : <VideoCard onPress={open} />;
}

function VideoCard({ onPress }: { onPress: () => void }) {
  const p = usePalette();
  // Sem a miniatura, fica o fundo em degradê do destaque.
  const [failed, setFailed] = useState(false);
  return (
    <Tap onPress={onPress} label={m.mobile_memory_video_label({ length })} style={styles.card}>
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
        {failed ? null : <Image source={{ uri: MEMORY_VIDEO_THUMBNAIL }} style={StyleSheet.absoluteFill} contentFit="cover"
          onError={() => setFailed(true)} accessible={false} />}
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
          <Text style={[styles.capText, styles.capTitle]} numberOfLines={1}>{m.mobile_memory_video_caption()}</Text>
          <Text style={styles.capText}>{m.mobile_memory_video_where({ length })}</Text>
        </View>
      </View>
    </Tap>
  );
}

function VideoPill({ onPress }: { onPress: () => void }) {
  const p = usePalette();
  return (
    <View style={styles.pillRow}>
      <Tap onPress={onPress} label={m.mobile_memory_video_pill_label({ length })} hitSlop={5}
        style={[styles.pill, { backgroundColor: p.s2, borderColor: p.line2 }]}>
        <View style={[styles.pillDot, { backgroundColor: p.acc }]}>
          <Svg width={11} height={11} viewBox="0 0 24 24" style={styles.pillIcon}><Path d={PLAY} fill={p.onAcc} /></Svg>
        </View>
        <Text style={[styles.pillText, { color: p.ink }]}>{m.mobile_memory_video_pill()}</Text>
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
