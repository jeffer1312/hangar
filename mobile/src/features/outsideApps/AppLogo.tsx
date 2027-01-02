import { Image } from 'expo-image';
import type { OutsideAppKind } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from '../config/colors';

const LOGOS: Partial<Record<OutsideAppKind, number>> = {
  muse: require('../../../assets/outside-apps/muse.png') as number,
  chatgpt: require('../../../assets/outside-apps/chatgpt.png') as number,
  claude: require('../../../assets/outside-apps/claude.png') as number,
  grok: require('../../../assets/outside-apps/grokbot.png') as number,
};

/** O ícone do próprio app, como a pessoa o conhece; sem logo, o "+" de outro app. */
export function AppLogo({ kind, size, color }: { kind: OutsideAppKind; size: number; color?: string }) {
  const c = useSettingsColors();
  const source = LOGOS[kind];
  return source === undefined ? <Icon name="Plus" size={size * 0.7} color={color ?? c.muted} />
    : <Image source={source} style={{ width: size, height: size, borderRadius: size * 0.26 }} contentFit="cover" accessible={false} />;
}
