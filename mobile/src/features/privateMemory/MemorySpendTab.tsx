import { useState } from 'react';
import { Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import { intlLocale, type DreamConfig, type DreamStatus } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ApiKeyPickerRow } from '../apiKeys/ApiKeyPickerRow';
import { usePalette } from '../assistant/AssistantPageParts';
import type { Dream } from '../dream/useDream';
import { DreamReady, DreamStatusRow, useDreamFields } from './DreamFields';
import { useMemory } from './MemoryModel';
import { capFillPercent, usd } from './memoryPageModel';
import { MEMORY_ROUTES } from './memoryRoutes';
import { MemoryTab } from './MemoryTab';
import { Foot, Group, Meter, Row, Section, Value } from './pageParts';

/** Gasto: quanto a chave gastou no mês, os tetos, a chave e o caminho para escolher quem paga cada projeto. */
export function MemorySpendTab() {
  const { d } = useMemory();
  return <MemoryTab><DreamReady d={d}>{(config, status) => <Spend d={d} config={config} status={status} />}</DreamReady></MemoryTab>;
}

function Spend({ d, config, status }: { d: Dream; config: DreamConfig; status: DreamStatus | null }) {
  const router = useRouter();
  const p = usePalette();
  const fields = useDreamFields(d);
  const [bound, setBound] = useState(false);
  const { dreamer, busy } = d;
  const locale = intlLocale();
  const cap = config.month_cap_usd;
  const capText = cap === null ? m.mobile_memory_no_cap() : usd(cap, locale);
  return <>
    {status ? <View style={styles.hero}>
      <Text style={[styles.value, { color: p.ink }]} accessibilityRole="header" numberOfLines={1} adjustsFontSizeToFit>{usd(status.month.key_usd, locale)}</Text>
      <Text style={[styles.text, { color: p.sub }]}>{m.mobile_memory_spend_month({ cap: cap === null ? capText : m.mobile_memory_stat_month_cap({ cap: capText }) })}</Text>
      {cap === null ? null : <Meter percent={capFillPercent(status.month.key_usd, cap)} />}
    </View> : <DreamStatusRow d={d} />}
    <View>
      <Group plain>
        <Row title={m.mobile_memory_dream_project_cap()} chevron disabled={busy} right={<Value text={usd(config.project_cap_usd, locale)} />}
          onPress={() => fields.show('project_cap_usd')} />
        <Row title={m.mobile_memory_dream_month_cap()} chevron disabled={busy} right={<Value text={capText} />} onPress={() => fields.show('month_cap_usd')} />
        {config.rounds_per_night === undefined ? null : <Row title={m.mobile_memory_dream_rounds()} chevron disabled={busy}
          right={<Value text={config.rounds_per_night === null ? m.mobile_memory_no_limit() : String(config.rounds_per_night)} />}
          onPress={() => fields.show('rounds_per_night')} />}
        <ApiKeyPickerRow page server={dreamer} feature="memory_dream" title={m.dream_key()} description="" disabled={busy}
          onBoundChange={setBound} onChanged={() => void d.reload()} />
        {!bound ? <Row title={m.dream_key()} description={m.dream_key_hint()} chevron disabled={busy}
          right={<Value text={config.api_key || '—'} />} onPress={() => fields.show('api_key')} /> : null}
      </Group>
      <Foot>{m.mobile_memory_dream_cap_foot()}</Foot>
    </View>
    <Section title={m.mobile_memory_pay_each()}>
      <Group plain>
        <Row title={m.mobile_memory_pay_each_pick()} chevron onPress={() => router.navigate(MEMORY_ROUTES.projects as never)}
          description={config.new_projects_mode === 'account' ? m.mobile_memory_pay_new_subscription() : m.mobile_memory_pay_new_api()} />
      </Group>
    </Section>
    {fields.sheet}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  hero: { alignItems: 'center', gap: theme.base.space[1], paddingTop: theme.base.space[4], paddingHorizontal: theme.base.space[4] },
  value: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, letterSpacing: -0.5, fontVariant: ['tabular-nums'] },
  text: { fontSize: theme.base.text.sm, lineHeight: 21, textAlign: 'center' },
}));
