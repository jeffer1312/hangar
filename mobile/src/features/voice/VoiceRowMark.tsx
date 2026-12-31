import { View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';

/** Moldura da linha que a voz alcançou, ou que ela disse ter mexido sem mexer. */
export function VoiceRowMark({ mark }: { mark: 'reached' | 'warned' | null }) {
  const { theme } = useUnistyles();
  if (!mark) return null;
  const color = mark === 'warned' ? theme.tokens.status.warning : theme.tokens.accent.base;
  return <View testID={`voice-row-${mark}`} pointerEvents="none" style={[styles.frame, { borderColor: color }]}>
    <View style={[styles.fill, { backgroundColor: color }]} />
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  frame: { position: 'absolute', left: 2, right: 2, top: 2, bottom: 2, borderWidth: 1.5, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  fill: { flex: 1, opacity: 0.14 },
}));
