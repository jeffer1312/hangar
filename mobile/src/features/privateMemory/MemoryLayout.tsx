import { useEffect, useMemo } from 'react';
import { Stack, useIsFocused, useRouter } from 'expo-router';
import { NativeTabs } from 'expo-router/unstable-native-tabs';
import { useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { SettingsHeaderAction } from '../config/SettingsHeader';
import { publishTips } from '../tour/anchors';
import { MemoryProvider, useMemory } from './MemoryModel';
import { machinesToCheck } from './memoryPageModel';
import { MEMORY_ROUTES } from './memoryRoutes';
import { memoryTipIds, memoryTipPage } from './memoryTips';

/** Memória em cinco abas na barra nativa; o estado fica no provedor e vale para todas. */
export function MemoryLayout() {
  return <MemoryProvider><MemoryTabs /></MemoryProvider>;
}

function MemoryTabs() {
  const { theme } = useUnistyles();
  const router = useRouter();
  const { sync } = useMemory();
  const waiting = sync.state.kind === 'ok' ? machinesToCheck(sync.state.data.links) : 0;
  useMemoryTips();
  // O cabeçalho é da rota "memoria" da pilha: dentro de uma aba, o Stack.Screen mexeria na aba, não na pilha.
  const options = useMemo(() => ({ headerRight: () => <SettingsHeaderAction icon="CircleHelp" label={m.mobile_memory_how_title()}
    onPress={() => router.push(MEMORY_ROUTES.how as never)} /> }), [router]);
  return <>
    <Stack.Screen options={options} />
    <NativeTabs tintColor={theme.tokens.accent.base} screenListeners={{ tabPress: () => haptic.selection() }}>
      <NativeTabs.Trigger name="index">
        <NativeTabs.Trigger.Label>{m.mobile_memory_tab_notes()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf={{ default: 'doc.text', selected: 'doc.text.fill' }} md="description" />
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="sonho">
        <NativeTabs.Trigger.Label>{m.mobile_memory_dream()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf={{ default: 'moon', selected: 'moon.fill' }} md="bedtime" />
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="projetos">
        <NativeTabs.Trigger.Label>{m.mobile_memory_projects()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf={{ default: 'folder', selected: 'folder.fill' }} md="folder" />
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="gasto">
        <NativeTabs.Trigger.Label>{m.mobile_memory_tab_spend()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf={{ default: 'dollarsign.circle', selected: 'dollarsign.circle.fill' }} md="payments" />
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="ajustes">
        <NativeTabs.Trigger.Label>{m.mobile_memory_tab_settings()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf="slider.horizontal.3" md="tune" />
        <NativeTabs.Trigger.Badge hidden={waiting === 0}>{String(waiting)}</NativeTabs.Trigger.Badge>
      </NativeTabs.Trigger>
    </NativeTabs>
  </>;
}

/** Publica as dicas da Memória enquanto ela está em foco e já se sabe quais peças este servidor tem. */
function useMemoryTips() {
  const router = useRouter();
  const focused = useIsFocused();
  const { page: { config, places: read }, places, canSync } = useMemory();
  const ready = config.kind !== 'loading' && read.kind !== 'loading';
  const ids = ready ? memoryTipIds({ config: config.kind === 'ok' ? config.data : null, places, canSync }).join('|') : '';
  useEffect(() => {
    if (!focused || !ids) return;
    publishTips(memoryTipPage(ids.split('|'), router));
    return () => publishTips(null);
  }, [focused, ids, router]);
}
