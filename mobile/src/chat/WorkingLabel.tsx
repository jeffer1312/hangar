import { memo, useState } from 'react';
import { Text, View } from 'react-native';
import { useDerivedValue } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { BAND, LitText } from '../ui/ShimmerText';
import { WorkingOrb } from '../ui/WorkingOrb';
import { ORB, ORB_PASS_MS, type OrbActivity } from '../ui/orbFrame';
import { useLoop } from '../ui/useLoop';
import { useNativeLoop } from '../ui/useNativeLoop';

// A luz entra antes da bolinha e sai depois da palavra.
const ENTER = 40;
const LEAVE = 50;

/** A bolinha da atividade e a palavra ao lado, com uma luz só atravessando as duas. Em `memo`: o relógio da linha
 *  redesenha a cada segundo, isto não. */
export const WorkingLabel = memo(function WorkingLabel({ text, activity, strong = false }: { text: string; activity: OrbActivity; strong?: boolean }) {
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(0);
  const textStyle = strong ? styles.strong : styles.text;
  const textAt = ORB + theme.base.space[2];
  const end = textAt + width;
  // A volta não depende da largura: rótulo que muda no meio da passada não a recomeça.
  const { value: pass, running, reduced } = useLoop(true, ORB_PASS_MS);
  const light = useDerivedValue(() => -ENTER + pass.value * (end + ENTER + LEAVE), [end]);
  const textPass = useNativeLoop(running, ORB_PASS_MS, { restart: true });
  const bandAt = -textAt - BAND / 2;
  return (
    <View style={styles.row}>
      <WorkingOrb activity={activity} light={light} running={running} reduced={reduced} color={theme.tokens.accent.base} litColor={theme.tokens.text.primary} />
      {reduced
        ? <Text style={[textStyle, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{text}</Text>
        : <LitText text={text} style={textStyle} color={theme.tokens.text.muted} litColor={theme.tokens.text.primary}
            pass={textPass} from={bandAt - ENTER} to={bandAt + end + LEAVE} running={running && width > 0} width={width} onWidth={setWidth} />}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexShrink: 1, minWidth: 0 },
  text: { flexShrink: 1, fontSize: theme.base.text.xs },
  strong: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
}));
