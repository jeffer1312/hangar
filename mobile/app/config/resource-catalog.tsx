import { useEffect, useMemo, useState } from 'react';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { mkMarkdownStyle } from '../../src/chat/AssistantBubble';
import { useUnistyles } from 'react-native-unistyles';
import { Pressable, Text, TextInput, View } from 'react-native';
import { fold, getResourceCatalog, type ResourceCatalog } from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { Pill } from '../../src/features/config/PageHeader';
import { useSettingsColors } from '../../src/features/config/colors';
import { catalogSummary, ResourceCatalogRow } from '../../src/features/config/resource-catalog-row';
import { TourAnchor } from '../../src/features/tour/TourAnchor';
import { useServers } from '../../src/stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';

export default function CatalogSettings() {
  const server = useServers(s => s.active());
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const markdown = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const mutedText = { color: c.muted, fontSize: theme.base.text.sm };
  const bodyText = { color: c.text, fontSize: theme.base.text.sm };
  const [result, setResult] = useState<{ server: typeof server; data?: ResourceCatalog; error?: string }>();
  const [revision, setRevision] = useState(0);
  const [tab, setTab] = useState<keyof ResourceCatalog>('skills');
  const [query, setQuery] = useState('');
  const [alphabetical, setAlphabetical] = useState(false);
  const [expanded, setExpanded] = useState('');
  const [method, setMethod] = useState(false);
  useEffect(() => {
    if (!server) return;
    const controller = new AbortController();
    setResult(undefined);
    getResourceCatalog(server, controller.signal).then(data => {
      if (!controller.signal.aborted) setResult({ server, data });
    }).catch((err: unknown) => {
      if (!controller.signal.aborted) setResult({ server, error: err instanceof Error ? err.message : m.native_invalid_response() });
    });
    return () => controller.abort();
  }, [server, revision]);

  const current = result?.server === server ? result : undefined;
  const data = current?.data;
  const rows = data?.[tab] ?? [];
  const total = rows.reduce((n, item) => item.inactive_reason ? n : n + item.catalog, 0);
  const totalLabel = rows.some(item => item.inactive_reason) ? m.native_catalog_available_total : m.native_catalog_total;
  const filter = fold(query.trim());
  const visible = rows.filter(i => fold(i.name + ' ' + catalogSummary(i) + ' ' + i.description).includes(filter))
    .sort((a, b) => (alphabetical ? 0 : b.catalog - a.catalog) || a.name.localeCompare(b.name));
  return <Pagina>
    <Text style={mutedText}>{m.native_catalog_intro()}</Text>
    {server && <View style={{ alignSelf: 'flex-start' }}>
      <Pill label={m.native_catalog_refresh()} icon="RefreshCw" onPress={() => setRevision(i => i + 1)} />
    </View>}
    {!server || !data ? <Text style={mutedText}>{!server ? m.native_settings_offline() : current?.error ?? m.native_loading()}</Text> :
      <>
        <TourAnchor id="settings-resource-catalog"><View style={{ flexDirection: 'row', gap: theme.base.space[2] }}>
          {(['skills', 'tools'] as const).map(key => <Pressable key={key} accessibilityRole="tab" accessibilityState={{ selected: key === tab }}
            onPress={() => { setTab(key); setExpanded(''); setQuery(''); }} style={{ padding: theme.base.space[3], borderBottomWidth: 2, borderColor: key === tab ? c.accent : c.border }}>
            <Text style={bodyText}>{key === 'skills' ? m.native_catalog_skills() : m.native_catalog_mcp()} ({data[key].length})</Text>
          </Pressable>)}
        </View></TourAnchor>
        <Text style={bodyText}>{totalLabel({ n: String(total) })}</Text>
        <TextInput accessibilityLabel={m.native_catalog_search()} placeholder={m.native_catalog_search()} placeholderTextColor={c.muted}
          style={{ padding: theme.base.space[3], ...bodyText, borderColor: c.borderStrong, borderWidth: 1, borderRadius: theme.base.radius.md }} value={query} onChangeText={setQuery} />
        <Pill label={alphabetical ? m.native_catalog_alpha() : m.native_catalog_weight()} onPress={() => setAlphabetical(v => !v)} />
        <View>{visible.map(item => {
          const open = expanded === item.name;
          const details = item.details ?? item.description;
          return <View key={item.name}>
            <Pressable accessibilityRole="button" accessibilityState={{ expanded: open }}
              onPress={() => setExpanded(open ? '' : item.name)}><ResourceCatalogRow item={item} expanded={open} /></Pressable>
            {open && (item.load === null ? <Text selectable style={bodyText}>{details}</Text>
              : <EnrichedMarkdownText markdown={details} markdownStyle={markdown} flavor="github" />)}
          </View>;
        })}</View>
        {visible.length === 0 && <Text style={mutedText}>{m.native_catalog_empty()}</Text>}
        <Pill label={m.native_catalog_method()} onPress={() => setMethod(v => !v)} />
        {method && <Text style={mutedText}>{m.native_catalog_explanation()}</Text>}
      </>}
  </Pagina>;
}
