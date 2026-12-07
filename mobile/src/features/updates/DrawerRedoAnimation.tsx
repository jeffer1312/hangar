import { View } from 'react-native';
import Animated, { useAnimatedStyle, useReducedMotion, withTiming } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { ConnectFooter, DrawerItem } from '../sessions/DrawerParts';
import { dollars } from '../usage/costs-model';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `gaveta-do-celular`: a gaveta nova com o destaque passando por Custos (o gasto de hoje) e Servidores
// (quantos estão ligados), e quem entrou no Hangar Connect aparecendo no rodapé.
const CYCLE = 6;
const COSTS = 1.2;
const SERVERS = 2.6;
const FOOT = 4;
const STEPS = [COSTS, SERVERS, FOOT];
// Movimento reduzido: tudo à vista, que é o que a novidade promete.
const STILL = 5;
const FADE = { duration: 240 };

export function DrawerRedoAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced);
  const current = t >= SERVERS ? 'servers' : t >= COSTS ? 'costs' : 'home';
  const foot = t >= FOOT;
  const footStyle = useAnimatedStyle(() => ({ opacity: reduced ? (foot ? 1 : 0) : withTiming(foot ? 1 : 0, FADE) }), [foot, reduced]);
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <DrawerItem icon="House" label={m.menu_inicio()} right="12" current={current === 'home'} />
    <DrawerItem icon="CircleDollarSign" label={m.nav_custos()} sub={t >= COSTS ? m.drawer_cost_today({ valor: dollars(4.1) }) : undefined} current={current === 'costs'} />
    <DrawerItem icon="GitPullRequest" label={m.native_review_title()} />
    <DrawerItem icon="Server" label={m.maquinas_titulo()} sub={t >= SERVERS ? m.drawer_servers_online({ n: '2', total: '3' }) : undefined} current={current === 'servers'} />
    {/* O rodapé fica no layout mesmo invisível: a altura não muda de um quadro para outro. */}
    <Animated.View style={[styles.foot, footStyle]}>
      <ConnectFooter name={m.news_drawer_sample_name()} email={m.news_drawer_sample_email()} />
    </Animated.View>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    gap: theme.base.space[0.5], padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  foot: { marginTop: theme.base.space[2], paddingTop: theme.base.space[2], borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: theme.tokens.border.subtle },
}));
