import { View } from 'react-native';
import Animated, { FadeIn } from 'react-native-reanimated';
import { AppearanceTabs } from '../config/AppearanceTabs';
import { useScriptStep } from './scriptStep';
import { useStageStill } from './useStageStill';

const STEPS = [2, 4];
const noop = () => {};

export function AppearanceSectionsAnimation({ width }: { width: number }) {
  const { stage, still } = useStageStill();
  const t = useScriptStep(STEPS, 6, 0, still);
  const section = t < 2 ? 'theme' : t < 4 ? 'reading' : 'list';
  return (
    <View ref={stage} style={{ width }} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <View style={{ opacity: 0 }}>
        <AppearanceTabs current="theme" compact={false} onPick={noop} onExpand={noop} />
      </View>
      <Animated.View key={section} entering={still ? undefined : FadeIn.duration(140)} style={{ position: 'absolute', left: 0, right: 0 }}>
        <AppearanceTabs current={section} compact={t >= 2} onPick={noop} onExpand={noop} />
      </Animated.View>
    </View>
  );
}
