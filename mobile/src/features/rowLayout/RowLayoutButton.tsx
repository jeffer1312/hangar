import { View, type StyleProp, type ViewStyle } from 'react-native';
// O do gesture-handler, como os outros botões do cabeçalho: no Android a gaveta (RNGH) disputa o toque do Pressable comum.
import { Pressable } from 'react-native-gesture-handler';
import { useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { useTourAnchor } from '../tour/TourAnchor';
import * as m from '@hangar/core/src/paraglide/messages';

/** O atalho do editor das linhas no cabeçalho da lista (e na barra do tablet): é ali que a dica do tour aponta. */
export function RowLayoutButton({ style }: { style: StyleProp<ViewStyle> }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const anchor = useTourAnchor('row-layout');
  return <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false}>
    <Pressable onPress={() => router.push('/row-layout' as never)} style={style} hitSlop={4}
      accessibilityRole="button" accessibilityLabel={m.native_settings_row_layout_open()}>
      <Icon name="LayoutList" size={20} color={theme.tokens.text.secondary} />
    </Pressable>
  </View>;
}
