import { Pressable, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { fmtBytes } from '@hangar/core';
import { Icon } from './Icon';
import { superficie } from '../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';
import type { PickedAttachment } from './attachmentPicker';

// O anexo à espera do Enviar, acima do campo: miniatura (ou clipe), nome, tamanho e remover.
export function AttachmentPreview({ attachment, onRemove, disabled, style }: {
  attachment: PickedAttachment;
  onRemove: () => void;
  disabled?: boolean;
  style?: StyleProp<ViewStyle>;
}) {
  const { theme } = useUnistyles();
  return (
    <View style={[styles.preview, { backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.subtle }, style]}>
      {attachment.kind === 'image' ? (
        <Image source={{ uri: attachment.uri }} style={styles.thumb} contentFit="cover" transition={150} />
      ) : (
        <View style={[styles.fileIcon, { backgroundColor: superficie(theme) }]}>
          <Icon name="Paperclip" size={18} color={theme.tokens.text.secondary} />
        </View>
      )}
      <View style={styles.info}>
        <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>{attachment.name}</Text>
        {attachment.size ? (
          <Text style={[styles.meta, { color: theme.tokens.text.muted }]}>{fmtBytes(attachment.size)}</Text>
        ) : null}
      </View>
      <Pressable
        onPress={onRemove}
        disabled={disabled}
        style={[styles.remove, { borderColor: theme.tokens.border.subtle }, disabled && styles.disabled]}
        accessibilityLabel={m.board_remover_anexo()}
        accessibilityRole="button"
        accessibilityState={{ disabled: !!disabled }}
      >
        <Icon name="X" size={16} color={theme.tokens.text.secondary} />
      </Pressable>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  preview: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    padding: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
  },
  thumb: { width: 48, height: 48, borderRadius: theme.base.radius.sm, backgroundColor: superficie(theme) },
  fileIcon: { width: 48, height: 48, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  info: { flex: 1, gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  meta: { fontSize: theme.base.text.xs },
  remove: { width: 44, height: 44, borderRadius: theme.base.radius.full, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  disabled: { opacity: 0.5 },
}));
