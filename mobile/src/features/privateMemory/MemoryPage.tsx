import { useCallback, useRef, useState } from 'react';
import { RefreshControl, Text, View, type ScrollView } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { Stack, useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { dreamNextText, startDream } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { prefs } from '../../stores/prefs';
import { toast } from '../../ui/Toast';
import { Pagina } from '../config/Pagina';
import { Reveal, usePalette } from '../assistant/AssistantPageParts';
import { useDream } from '../dream/useDream';
import { MemoryActivityBlock } from './MemoryActivityBlock';
import { MemoryDreamBlock } from './MemoryDreamBlock';
import { MemoryMachinesBlock } from './MemoryMachinesBlock';
import { MemoryPlacesBlock, type PlaceTarget } from './MemoryPlacesBlock';
import { MemoryTransferBlock } from './MemoryTransferBlock';
import { MemoryFilesBlock, MemorySearchBlock, MemoryWriterBlock } from './MemorySettingsBlocks';
import { MemoryHero, MemoryHow, MemoryStatsBlock } from './MemoryTop';
import { StateRow } from './pageParts';
import { useDreamRuns, useMemoryPage, useMemoryServer } from './useMemoryPage';

const HOW_HIDDEN = 'memory.howHidden';
const readHidden = () => { try { return prefs.getBoolean(HOW_HIDDEN) === true; } catch { return false; } };

/** Configurações › Memória no celular: uma coluna, na ordem do mock aprovado (aprovado-celular.html, opção B). */
export function MemoryPage() {
  const router = useRouter();
  const p = usePalette();
  const reduced = useReducedMotion();
  const server = useMemoryServer();
  const d = useDream();
  const page = useMemoryPage(server);
  const dreamRuns = useDreamRuns(d.dreamer);
  const scrollRef = useRef<ScrollView>(null);
  // Onde o "Como funciona" fica na rolagem: o topo do bloco do topo mais a posição dele dentro do bloco.
  const topY = useRef(0);
  const howY = useRef(0);
  const [howHidden, setHowHidden] = useState(readHidden);
  const [refreshing, setRefreshing] = useState(false);

  const setHidden = useCallback((hidden: boolean) => {
    setHowHidden(hidden);
    // Sem armazenamento, a escolha vale até fechar o app.
    try { prefs.set(HOW_HIDDEN, hidden); } catch { /* fica só na tela */ }
  }, []);
  const showHow = () => {
    setHidden(false);
    // Espera o bloco abrir para rolar até ele.
    setTimeout(() => scrollRef.current?.scrollTo({ y: Math.max(0, topY.current + howY.current), animated: !reduced }), reduced ? 0 : 260);
  };
  const refresh = async () => {
    setRefreshing(true);
    try { await Promise.all([d.refresh(), page.load()]); dreamRuns.reload(); } finally { setRefreshing(false); }
  };
  const open = ({ place, name, dir, team }: PlaceTarget) => router.push({ pathname: '/config/memoria-place',
    params: { place, name, ...(dir ? { dir } : {}), ...(team ? { team: '1' } : {}) } } as never);

  const config = page.config;
  const places = page.places.kind === 'ok' ? page.places.data : null;
  const dreaming = !!d.status?.running || !!d.progress;
  const storageDir = places?.storage_dir ?? (config.kind === 'ok' ? config.data.effective_storage_dir : undefined);
  const syncProject = places?.sync_supported ? places.projects[0]?.id : undefined;

  return (
    <Pagina scrollRef={scrollRef} refreshControl={<RefreshControl refreshing={refreshing} onRefresh={() => void refresh()} />}>
      <Stack.Screen options={{ title: '' }} />
      <View style={styles.column}>
        <Reveal><Text style={[styles.big, { color: p.ink }]} accessibilityRole="header">{m.dream_title()}</Text></Reveal>
        {!server ? <StateRow text={m.mobile_memory_no_server()} /> : <>
          <View onLayout={(e) => { topY.current = e.nativeEvent.layout.y; }}><Reveal delay={40}>
            <MemoryHero config={config} machines={d.servers.length} nextDream={d.config?.enabled ? dreamNextText(d.config.hour) : ''}
              dreaming={dreaming} canDream={!!d.dreamer && !d.busy} busy={page.busy} onRetry={() => void page.load()}
              onToggle={(enabled) => void page.change({ enabled })} onHow={showHow}
              onDream={() => {
                const dreamer = d.dreamer;
                if (!dreamer) return;
                // Com todos desligados, a rodada acabaria na hora sem ler nada; só o arquivo global de preferências ainda rende uma.
                const preferences = !d.status?.private_memory && d.config?.user_memory;
                if (d.status?.projects.length && !d.status.projects.some((x) => x.enabled) && !preferences) { toast.erro(m.mobile_memory_dream_needs_project()); return; }
                void d.act(() => startDream(dreamer));
              }} />
            <MemoryHow open={!howHidden} onHide={() => { setHidden(true); toast.passive(m.mobile_memory_how_hidden()); }} onLayout={(y) => { howY.current = y; }} />
          </Reveal></View>
          <Reveal delay={80}><MemoryStatsBlock stats={page.stats} onRetry={page.reloadData} /></Reveal>
          <Reveal delay={120}><MemoryPlacesBlock places={page.places} onRetry={page.reloadData} onOpen={open} /></Reveal>
          <MemoryWriterBlock config={config} busy={page.busy} change={page.change} onRetry={() => void page.load()} />
          <MemorySearchBlock server={server} config={config} semantic={places?.semantic} busy={page.busy} change={page.change} onRetry={() => void page.load()} />
          <MemoryDreamBlock d={d} runs={dreamRuns.runs} />
          {syncProject ? <MemoryMachinesBlock key={`${server.id}:${syncProject}`} server={server} project={syncProject} labelOf={d.labelOf} /> : null}
          {storageDir ? <MemoryFilesBlock dir={storageDir} /> : null}
          {places ? <MemoryTransferBlock server={server} places={places} onChanged={page.reloadData} /> : null}
          <MemoryActivityBlock activity={page.activity} onRetry={page.reloadData} />
        </>}
      </View>
    </Pagina>
  );
}

const styles = StyleSheet.create((theme) => ({
  column: { gap: theme.base.space[5], paddingHorizontal: theme.base.space[1] },
  big: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, letterSpacing: -0.5, marginHorizontal: theme.base.space[0.5] },
}));
