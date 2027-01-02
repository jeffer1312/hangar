import { useContext, useEffect, useState } from 'react';
import { Text, useWindowDimensions, View } from 'react-native';
import Animated, { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { useIsFocused, useRouter } from 'expo-router';
import { heavyHeadline, type HeavyReading } from '@hangar/core';
import { InfoNotice } from '../config/InfoNotice';
import { Pagina } from '../config/Pagina';
import { useSettingsColors } from '../config/colors';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { SPACE } from '../../theme/scale';
import { SLIDE } from '../../ui/motion';
import { ScrollWatch, useScrollWatch } from '../../ui/onScreen';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { HeavyHeading, HeavyMachineCard, HeavyOutCard, HeavyOutRow, HeavyPendingCard } from './HeavyMachineCard';
import { chooseHeavyRole, retryHeavy, useHeavyMachines, type HeavyRow } from './heavyMachines';
import * as m from '@hangar/core/src/paraglide/messages';

// Daqui para cima (tablet), dois cartões por linha.
const TWO_COLUMNS = 640;
// Mais que isto não cabe lado a lado nem no tablet.
const OUT_IN_LINE = 3;

/** Sem resposta de ninguém não se sabe o que roda. */
const answered = (reading: HeavyReading) => 'machine' in reading || reading.out !== 'offline';

/** O que cada máquina faz pelas outras quando um comando pesado sai daqui: todas juntas, com o que roda agora em cada uma. */
export default function HeavyCommands() {
  const router = useRouter();
  const ready = useServers((s) => s.ready);
  const away = useContext(WorkingMarkPaused);
  const watching = useIsFocused() && !away;
  const { rows, nameOf } = useHeavyMachines(watching);
  // Os nomes e os ícones das etiquetas vêm da lista ao vivo.
  useEffect(() => useSessions.getState().retain(), []);
  const c = useSettingsColors();
  const scroll = useScrollWatch();
  const still = useReducedMotion();
  // Antes da medida vale a janela menos as margens da página: os cartões não trocam de largura ao abrir.
  const window = useWindowDimensions();
  const [measured, setMeasured] = useState<number | null>(null);
  const width = measured ?? window.width - 2 * SPACE[3];
  const wide = width >= TWO_COLUMNS;

  if (!ready) return <Pagina><InfoNotice text={m.native_server_loading()} /></Pagina>;
  if (!rows.length) return <Pagina><InfoNotice text={m.maquinas_vazio()} /></Pagina>;

  const readings = rows.flatMap(({ entry }) => entry.reading ?? []);
  const outs = rows.flatMap((row) => (row.entry.reading && 'out' in row.entry.reading ? [{ ...row, out: row.entry.reading.out }] : []));
  const inLine = wide && outs.length <= OUT_IN_LINE;
  const update = ({ server }: HeavyRow) => router.push({ pathname: '/config/maquina', params: { id: server.id, view: 'maintenance' } } as never);

  return (
    <WorkingMarkPaused.Provider value={!watching}>
      <ScrollWatch.Provider value={scroll.value}>
        <Pagina onScroll={scroll.onScroll}>
          <HeavyHeading title={!readings.length ? m.native_server_loading() : readings.some(answered) ? heavyHeadline(readings) : ''} />
          <View onLayout={(event) => setMeasured(event.nativeEvent.layout.width)} style={[styles.cards, wide && styles.grid]}>
            {rows.map(({ server, name, icon, entry }) => {
              const cell = wide ? { width: Math.floor((width - SPACE[3]) / 2) } : undefined;
              const { reading } = entry;
              if (!reading) return <HeavyPendingCard key={server.id} name={name} icon={icon} style={cell} />;
              if ('out' in reading) return null;
              return <HeavyMachineCard key={server.id} name={name} icon={icon} machine={reading.machine} choosing={entry.choosing} failed={entry.failed}
                nameOf={nameOf} onChoose={(role) => { void chooseHeavyRole(server, role); }} wide={wide} style={cell} />;
            })}
          </View>
          {outs.length ? <Animated.View layout={still ? undefined : SLIDE} style={styles.outs}>
            <Text accessibilityRole="header" style={[styles.outTitle, { color: c.muted }]}>{m.heavy_cannot()}</Text>
            <HeavyOutCard inLine={inLine}>
              {outs.map((row, index) => <HeavyOutRow key={row.server.id} name={row.name} icon={row.icon} out={row.out} first={index === 0} inLine={inLine}
                onRetry={() => retryHeavy(row.server)} onUpdate={() => update(row)} />)}
            </HeavyOutCard>
          </Animated.View> : null}
        </Pagina>
      </ScrollWatch.Provider>
    </WorkingMarkPaused.Provider>
  );
}

const styles = StyleSheet.create((theme) => ({
  cards: { gap: theme.base.space[3] },
  grid: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'flex-start' },
  outs: { gap: theme.base.space[2] },
  outTitle: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, paddingHorizontal: theme.base.space[1] },
}));
