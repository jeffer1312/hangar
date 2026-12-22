import { Pressable, type StyleProp, type ViewStyle } from 'react-native';
import { useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { ownUpdatableServers } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useServers } from '../../stores/servers';
import { TourAnchor } from '../tour/TourAnchor';
import { nightClock, nightTonight } from './model';
import { useNight } from './store';

/** A lua da barra do tablet, que não tem o menu do celular nem a faixa da lista: acesa, o modo está ligado. */
export function NightButton({ style }: { style?: StyleProp<ViewStyle> }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const night = nightTonight(useNight((s) => s.machines), Date.now());
  const ownsMachine = useServers((s) => ownUpdatableServers(s.servers).length > 0);
  if (!ownsMachine) return null;
  return (
    <TourAnchor id="home-night">
      <Pressable onPress={() => router.push('/night' as never)} style={style} accessibilityRole="button" accessibilityLabel={m.night_title()}
        accessibilityValue={night?.endsAt ? { text: m.night_until({ time: nightClock(night.endsAt) }) } : undefined}>
        <Icon name="Moon" size={20} color={night ? theme.tokens.accent.base : theme.tokens.text.secondary} />
      </Pressable>
    </TourAnchor>
  );
}
