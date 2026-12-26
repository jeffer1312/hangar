import { Pressable, Text, View } from 'react-native';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { fmtBytes } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import type { PickedAttachment } from '../../ui/attachmentPicker';
import { superficie } from '../../theme/superficie';
import { useVideoThumb } from '../attachments/videoThumb';
import type { IncomingShare } from './incomingShare';

const isVideo = (f: PickedAttachment) => f.mime.startsWith('video/');

function kindOf(f: PickedAttachment): { label: string; icon: IconName } {
  if (f.kind === 'image') return { label: m.share_in_kind_image(), icon: 'Image' };
  if (isVideo(f)) return { label: m.share_in_kind_video(), icon: 'Video' };
  if (f.mime.startsWith('audio/')) return { label: m.share_in_kind_audio(), icon: 'Music' };
  return { label: m.share_in_kind_file(), icon: 'Paperclip' };
}

function VideoThumb({ uri }: { uri: string }) {
  const { theme } = useUnistyles();
  const thumb = useVideoThumb(uri);
  return thumb ? <Image source={thumb} style={styles.thumb} contentFit="cover" />
    : <View style={[styles.thumb, styles.icon]}><Icon name="Video" size={20} color={theme.tokens.text.secondary} /></View>;
}

/** O que a pessoa compartilhou: miniatura, nome, tipo e tamanho. */
export function SharePreview({ share }: { share: IncomingShare }) {
  const { theme } = useUnistyles();
  const { files, text, link } = share;
  const first = files[0];
  const size = files.reduce((n, f) => n + (f.size ?? 0), 0);
  const kind = !first ? { label: link ? m.share_in_kind_link() : m.share_in_kind_text(), icon: (link ? 'Link' : 'FileText') as IconName }
    : files.length > 1 ? { label: m.native_capsule_files({ n: files.length }), icon: 'Paperclip' as IconName } : kindOf(first);
  return (
    <View style={[styles.card, { backgroundColor: superficie(theme, 0.6), borderColor: theme.tokens.border.subtle }]}>
      {first?.kind === 'image' ? <Image source={{ uri: first.uri }} style={styles.thumb} contentFit="cover" />
        : first && isVideo(first) ? <VideoThumb uri={first.uri} />
        : <View style={[styles.thumb, styles.icon]}><Icon name={kind.icon} size={20} color={theme.tokens.text.secondary} /></View>}
      <View style={styles.info}>
        <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={first ? 1 : 2}>{first ? first.name : text}</Text>
        <Text style={[styles.meta, { color: theme.tokens.text.muted }]} numberOfLines={1}>
          {[kind.label, size ? fmtBytes(size) : null].filter(Boolean).join(' · ')}
        </Text>
        {first && text ? <Text style={[styles.meta, { color: theme.tokens.text.muted }]} numberOfLines={1}>{text}</Text> : null}
      </View>
    </View>
  );
}

export function NewWithShare({ share: { files, link }, onPress }: { share: IncomingShare; onPress: () => void }) {
  const { theme } = useUnistyles();
  const label = files.length > 1 ? m.share_in_new_with_files() : files.length ? m.share_in_new_with_file()
    : link ? m.share_in_new_with_link() : m.share_in_new_with_text();
  return (
    <Pressable onPress={onPress} accessibilityRole="button"
      style={({ pressed }) => [styles.fresh, { backgroundColor: superficie(theme, pressed ? 0.8 : 0.6) }]}>
      <Icon name="SquarePen" size={20} color={theme.tokens.accent.base} />
      <Text style={[styles.freshText, { color: theme.tokens.text.primary }]}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  fresh: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 48, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.lg },
  freshText: { flexShrink: 1, fontSize: theme.base.text.base },
  card: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[2], borderRadius: theme.base.radius.lg, borderWidth: 1 },
  thumb: { width: 52, height: 52, borderRadius: theme.base.radius.sm, backgroundColor: superficie(theme) },
  icon: { alignItems: 'center', justifyContent: 'center' },
  info: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.base },
  meta: { fontSize: theme.base.text.sm },
}));
