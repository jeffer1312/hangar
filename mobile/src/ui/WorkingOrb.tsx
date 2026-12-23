import { memo, useEffect, useMemo } from 'react';
import { View } from 'react-native';
import Animated, { useAnimatedProps, useFrameCallback, useSharedValue, type SharedValue } from 'react-native-reanimated';
import Svg, { Path } from 'react-native-svg';
import { ORB, ORB_TONES, orbPaths, type OrbActivity } from './orbFrame';
import { misturar } from '../theme/paleta';

const AnimatedPath = Animated.createAnimatedComponent(Path);
// Cada quadro refaz a geometria do SVG: 20 por segundo bastam para o giro.
const FRAME_MS = 50;
// Troca de atividade: os pontos andam do desenho antigo para o novo.
const SWITCH_S = 0.55;

function Tone({ index, paths, fill, opacity }: { index: number; paths: SharedValue<string[]>; fill: string; opacity: number }) {
  const props = useAnimatedProps(() => ({ d: paths.value[index] }));
  return <AnimatedPath animatedProps={props} fill={fill} fillOpacity={opacity} />;
}

/** A bolinha da atividade. `light` é onde está a luz, em px desde a borda esquerda dela; `running` e `reduced` são os
 *  do laço que a move. Com movimento reduzido fica de frente e parada; fora da vista, para no quadro em que está. */
export const WorkingOrb = memo(function WorkingOrb({ activity, light, running, reduced, color, litColor }: {
  activity: OrbActivity; light: SharedValue<number>; running: boolean; reduced: boolean; color: string; litColor: string;
}) {
  const still = useMemo(() => orbPaths(activity, 0, null), [activity]);
  const fills = useMemo(() => ORB_TONES.map(([lit]) => misturar(color, litColor, lit)), [color, litColor]);
  const paths = useSharedValue(still);
  const clock = useSharedValue(0);
  const last = useSharedValue(0);
  const shown = useSharedValue<OrbActivity>(activity);
  const from = useSharedValue<OrbActivity | null>(null);
  const switchedAt = useSharedValue(0);

  const frame = useFrameCallback(({ timestamp }) => {
    const step = timestamp - last.value;
    if (step < FRAME_MS) return;
    last.value = timestamp;
    clock.value += Math.min(step, 2 * FRAME_MS) / 1000;
    if (shown.value !== activity) {
      from.value = shown.value;
      shown.value = activity;
      switchedAt.value = clock.value;
    }
    const q = Math.min(1, (clock.value - switchedAt.value) / SWITCH_S);
    if (q >= 1) from.value = null;
    paths.value = orbPaths(activity, clock.value, light.value / ORB, from.value, q * q * (3 - 2 * q));
  }, false);
  useEffect(() => {
    frame.setActive(running);
    return () => frame.setActive(false);
  }, [frame, running]);

  return (
    <View style={{ width: ORB, height: ORB }} pointerEvents="none">
      <Svg width={ORB} height={ORB} viewBox={`0 0 ${ORB} ${ORB}`}>
        {ORB_TONES.map(([, opacity], i) => (reduced
          ? <Path key={i} d={still[i]} fill={fills[i]} fillOpacity={opacity} />
          : <Tone key={i} index={i} paths={paths} fill={fills[i]} opacity={opacity} />))}
      </Svg>
    </View>
  );
});
