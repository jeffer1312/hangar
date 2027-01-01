import { useEffect, useMemo, useRef, type ReactNode } from 'react';
import { Animated as NativeAnimated, View, type ImageStyle, type StyleProp } from 'react-native';
import { Image, type ImageProps } from 'expo-image';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSpring, withTiming } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { assistantCharacterUrl, assistantDrawingUrl, fileAuthHeader, type AssistantLook, type Server } from '@hangar/core';
import { useRouteBase } from '../../net/routeBase';
import { loopCurve, useNativeLoop } from '../../ui/useNativeLoop';
import { VoiceOrb } from '../voice/VoiceOrb';
import * as m from '@hangar/core/src/paraglide/messages';

const BREATH_MS = 4200;
const breath = (t: number) => 1 + 0.018 * Math.sin(2 * Math.PI * t);
const ORB_RADIUS = 62;
const CHARACTER = { width: 170, height: 176 };

/** O nome de cada personagem pronto; o que este app não conhece não aparece na folha. */
export const CHARACTER_NAMES: Readonly<Record<string, () => string>> = {
  orb: m.assistant_look_character_orb, robot: m.assistant_look_character_robot, owl: m.assistant_look_character_owl, capybara: m.assistant_look_character_capybara,
  pilot: m.assistant_look_character_pilot, domo: m.assistant_look_character_domo, mechanic: m.assistant_look_character_mechanic,
};

/** Uma imagem da máquina do Assistente. `cacheKey` diz qual é, sem o endereço: a guardada no aparelho serve por qualquer rota, e com a máquina fora. */
function MachineImage({ server, url, cacheKey, ...props }: { server: Server; url: (server: Server) => string; cacheKey: string } & Omit<ImageProps, 'source' | 'transition'>) {
  const base = useRouteBase(server);
  const reduced = useReducedMotion();
  const source = useMemo(() => ({ uri: url(server), headers: fileAuthHeader(server), cacheKey }), [server, base, cacheKey]);
  return <Image {...props} source={source} transition={reduced ? 0 : 180} />;
}

/** Uma imagem da aparência: um personagem ou `own:<arquivo>`. */
export function LookImage({ server, image, fit, style, onError }: {
  server: Server; image: string; fit: 'contain' | 'cover'; style: StyleProp<ImageStyle>; onError?: () => void;
}) {
  return <MachineImage server={server} url={(s) => assistantCharacterUrl(s, image)} cacheKey={`assistant-look:${server.id}:${image}`} contentFit={fit} style={style} onError={onError}
    accessible={false} importantForAccessibility="no-hide-descendants" />;
}

/** O desenho pronto que ainda não foi usado. Fica só na memória: descartado, ele some também do aparelho. */
export function DrawingImage({ server, id, label, style, onError }: { server: Server; id: string; label: string; style: StyleProp<ImageStyle>; onError: () => void }) {
  return <MachineImage server={server} url={(s) => assistantDrawingUrl(s, id)} cacheKey={`assistant-drawing:${server.id}:${id}`} cachePolicy="memory" contentFit="contain" style={style} onError={onError}
    accessible accessibilityRole="image" accessibilityLabel={label} />;
}

/** Quem acabou de ser escolhido chega crescendo; o que já estava na tela não. */
function Arrival({ fresh, children }: { fresh: boolean; children: ReactNode }) {
  const reduced = useReducedMotion();
  const shown = useSharedValue(fresh ? 0 : 1);
  const scale = useSharedValue(fresh && !reduced ? 0.82 : 1);
  useEffect(() => {
    shown.value = withTiming(1, { duration: 180 });
    scale.value = withSpring(1, { duration: 400, dampingRatio: 0.7 });
  }, [shown, scale]);
  const style = useAnimatedStyle(() => ({ opacity: shown.value, transform: [{ scale: scale.value }] }));
  return <Animated.View style={style}>{children}</Animated.View>;
}

/** O personagem parado, respirando enquanto a tela está à vista. O desenho que não carregou (`failed`) dá lugar ao orbe. */
export function AssistantCharacter({ server, look, active, failed, attempt, onFailed }: {
  server: Server; look: AssistantLook; active: boolean; failed: boolean; attempt: number; onFailed: () => void;
}) {
  const reduced = useReducedMotion();
  const loop = useNativeLoop(active && !reduced, BREATH_MS);
  const style = useMemo(() => ({ transform: [{ scale: loopCurve(loop, breath) }] }), [loop]);
  const { character } = look;
  const mounted = useRef(false);
  useEffect(() => { mounted.current = true; }, []);
  return <View style={styles.box} accessible={false} importantForAccessibility="no-hide-descendants">
    <NativeAnimated.View style={style}>
      <Arrival key={character} fresh={mounted.current}>
        {character === 'orb' || failed ? <VoiceOrb form="idle" radius={ORB_RADIUS} accent={look.accent} />
          : <LookImage key={attempt} server={server} image={character} fit="contain" style={CHARACTER} onError={onFailed} />}
      </Arrival>
    </NativeAnimated.View>
  </View>;
}

const styles = StyleSheet.create(() => ({
  box: { ...CHARACTER, alignItems: 'center', justifyContent: 'center' },
}));
