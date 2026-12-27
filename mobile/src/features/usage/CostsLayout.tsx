import { useCallback, useMemo } from 'react';
import { ScrollView, View } from 'react-native';
import { Stack, useRouter } from 'expo-router';
import { NativeTabs } from 'expo-router/unstable-native-tabs';
import { useUnistyles } from 'react-native-unistyles';
import { isFree } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { HeaderBack, useGlassHeader } from '../../ui/glassHeader';
import { haptic } from '../../ui/haptics';
import { SPACE } from '../../theme/scale';
import { CostsProvider, useCosts } from './CostsModel';
import { ReportSheet } from './CostsVisuals';
import { Action, Copy, number } from './ReportUI';

/** Custos em cinco abas na barra nativa; período, moeda e recorte ficam no provedor e valem para todas. */
export function CostsLayout() {
  return <CostsProvider><CostsTabs /></CostsProvider>;
}

function CostsTabs() {
  const { theme } = useUnistyles();
  const model = useCosts();
  const alerts = model.week.alerts;
  return <>
    <CostsHeader />
    <NativeTabs tintColor={theme.tokens.accent.base} screenListeners={{ tabPress: () => haptic.selection() }}>
      <NativeTabs.Trigger name="index">
        <NativeTabs.Trigger.Label>{m.custos_menu_resumo()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf={{ default: 'wallet.bifold', selected: 'wallet.bifold.fill' }} md="account_balance_wallet" />
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="semana">
        <NativeTabs.Trigger.Label>{m.mobile_costs_tab_week()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf="gauge.with.dots.needle.50percent" md="speed" />
        {/* O `hidden` do selo não esconde quando há texto: sem alerta, ele não entra. */}
        {alerts > 0 && <NativeTabs.Trigger.Badge>{String(alerts)}</NativeTabs.Trigger.Badge>}
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="gastos">
        <NativeTabs.Trigger.Label>{m.mobile_costs_tab_spend()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf={{ default: 'dollarsign.circle', selected: 'dollarsign.circle.fill' }} md="payments" />
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="quem">
        <NativeTabs.Trigger.Label>{m.mobile_costs_tab_who()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf={{ default: 'person.2', selected: 'person.2.fill' }} md="group" />
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="comparar">
        <NativeTabs.Trigger.Label>{m.custos_menu_comparar()}</NativeTabs.Trigger.Label>
        <NativeTabs.Trigger.Icon sf="arrow.left.arrow.right" md="compare_arrows" />
      </NativeTabs.Trigger>
    </NativeTabs>
    <ReportSheet open={model.methodOpen} onDismiss={() => model.setMethodOpen(false)} sizes={['large']} scrollable><Method onClose={() => model.setMethodOpen(false)} /></ReportSheet>
  </>;
}

// O cabeçalho é da rota "costs" da pilha: dentro de uma aba, o Stack.Screen mexeria na aba, não na pilha.
function CostsHeader() {
  const router = useRouter();
  const header = useGlassHeader();
  const { setMethodOpen } = useCosts();
  const canGoBack = router.canGoBack();
  const back = useCallback(() => router.back(), [router]);
  const openStats = useCallback(() => router.push('/stats' as never), [router]);
  const openMethod = useCallback(() => setMethodOpen(true), [setMethodOpen]);
  const options = useMemo(() => ({ ...header, headerLeft: canGoBack ? undefined : () => <HeaderBack onPress={back} />,
    headerRight: () => <View style={{ flexDirection: 'row' }}>
      <Action label={m.uso_painel_titulo()} icon="ChartNoAxesCombined" iconOnly onPress={openStats} />
      <Action label={m.custos_como_calculamos()} icon="Info" iconOnly onPress={openMethod} />
    </View>,
  }), [header, canGoBack, back, openStats, openMethod]);
  return <Stack.Screen options={options} />;
}

function Method({ onClose }: { onClose: () => void }) {
  const { report, equivalent, total, unknownCost, validRate } = useCosts();
  return <ScrollView contentContainerStyle={{ padding: SPACE[4], gap: SPACE[3] }}>
    <Copy title>{m.custos_como_calculamos()}</Copy>
    <Copy>{m.custos_aviso_estimativa()}</Copy><Copy>{m.custos_preco_tabela()}</Copy><Copy>{m.custos_metodo_standard()}</Copy><Copy>{m.custos_metodo_codex()}</Copy><Copy>{m.custos_metodo_opencode()}</Copy>
    <Copy>{`${m.custos_equivalente_cobrado()}: ${equivalent === null || unknownCost(total) ? '—' : number(equivalent)}`}</Copy><Copy>{m.custos_equivalente_metodo()}</Copy>
    <Copy>{`${m.custos_fontes()} ${m.custos_claude_code()} · Codex · Pi · omp · Kimi · Antigravity · OpenCode`}</Copy><Copy>{m.custos_tarifas()}{m.custos_tarifas_models()}</Copy>
    <Copy>{`${m.custos_cotacao()}: ${validRate ? m.custos_usd_brl({ taxa: number(report.usd_brl!, 4) }) : m.custos_cotacao_indisponivel()}`}</Copy>
    <Copy>{m.custos_custo_tabela()}{m.custos_nao_fatura()}{m.custos_assinatura()}</Copy>
    {report.sem_tarifa.some(isFree) && <Copy>{`${m.custos_modelos_gratis()}: ${report.sem_tarifa.filter(isFree).join(', ')} · ${m.custos_modelo_gratis_nenhum_dolar()}`}</Copy>}
    {report.sem_tarifa.some((model) => !isFree(model)) && <Copy>{`${m.custos_modelos_sem_tarifa()}: ${m.custos_aparecem_traco({ lista: report.sem_tarifa.filter((model) => !isFree(model)).join(', ') })}`}</Copy>}
    <Action label={m.native_close()} icon="X" onPress={onClose} />
  </ScrollView>;
}
