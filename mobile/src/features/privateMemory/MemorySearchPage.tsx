import { intlLocale, memorySemanticDescription, memorySemanticFailing, type MemoryConfig, type MemorySemanticOverview, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { ApiKeyPickerRow } from '../apiKeys/ApiKeyPickerRow';
import { TourAnchor } from '../tour/TourAnchor';
import { ConfigReady } from './ConfigReady';
import { MemoryScreen } from './MemoryTab';
import { Foot, Group, OptionRow, Row, Switch } from './pageParts';
import { useMemoryPage, useMemoryServer } from './useMemoryPage';

const BLOCKS = ['places'] as const;

/** "Como os agentes buscam": pelo sentido ou pelas palavras, a chave do OpenRouter, a cada mensagem e o primeiro pedido. */
export function MemorySearchPage() {
  const server = useMemoryServer();
  const page = useMemoryPage(server, BLOCKS);
  const overview = page.places.kind === 'ok' ? page.places.data.semantic : undefined;
  return (
    <MemoryScreen title={m.mobile_memory_search()}>
      <ConfigReady page={page}>{(data) => <Search server={server!} data={data} overview={overview} page={page} />}</ConfigReady>
    </MemoryScreen>
  );
}

function Search({ server, data, overview, page: { busy, change, load } }: {
  server: Server; data: MemoryConfig; overview?: MemorySemanticOverview; page: ReturnType<typeof useMemoryPage>;
}) {
  const semantic = data.semantic === true;
  const each = data.each_message;
  const available = semantic || data.semantic_available === true;
  const state = semantic && overview ? semanticState(overview) : null;
  return <>
    <Group plain>
      <OptionRow title={m.mobile_memory_search_meaning()} description={m.mobile_memory_search_meaning_hint()} checked={semantic} disabled={busy}
        onPress={() => {
          if (!available) { toast.erro(m.memory_search_needs_key()); return; }
          void change({ enabled: true, semantic: true });
        }} />
      <OptionRow title={m.mobile_memory_search_words()} description={m.mobile_memory_search_words_hint()} checked={!semantic} disabled={busy}
        onPress={() => void change({ enabled: true, semantic: false })} />
    </Group>
    <Group plain>
      <ApiKeyPickerRow page server={server} feature="memory_semantic" title={m.api_keys_semantic_key_label()}
        description="" noneLabel={m.api_keys_semantic_disabled()} disabled={busy} onChanged={() => void load()} />
      {state ? <Row title={state.title} description={state.description} /> : null}
      {each !== undefined ? <TourAnchor id="settings-memory-each-message"><Row title={m.native_memory_page_each_message()}
        description={m.native_memory_page_each_message_sub()}
        right={<Switch value={each} label={m.native_memory_page_each_message()} disabled={busy || (!each && !data.semantic_available)}
          onChange={(each_message) => void change({ enabled: true, each_message })} />} /></TourAnchor> : null}
      {semantic && !each ? <TourAnchor id="settings-memory-first-prompt"><Row title={m.mobile_memory_first_prompt()}
        right={<Switch value={data.first_prompt === true} label={m.mobile_memory_first_prompt()} disabled={busy}
          onChange={(first_prompt) => void change({ enabled: true, first_prompt })} />} /></TourAnchor> : null}
    </Group>
    {(semantic || each) && !data.semantic_available ? <Foot>{m.memory_search_key_missing()}</Foot> : null}
  </>;
}

/** Como está a busca pelo sentido: preparando (N de M) ou o problema; pronta ou desligada não ocupa linha, e a falha só de alguns
 *  projetos também não: a tentativa é automática e já vai ao diário. */
function semanticState(overview: MemorySemanticOverview): { title: string; description: string } | null {
  if (overview.state === 'off' || overview.state === 'ready') return null;
  const locale = intlLocale();
  if (overview.state === 'indexing') {
    return { title: m.mobile_memory_semantic_preparing(),
      description: m.mobile_memory_semantic_progress({ indexed: overview.indexed.toLocaleString(locale), total: overview.total.toLocaleString(locale) }) };
  }
  const failing = memorySemanticFailing(overview);
  // Chave e cota valem para todos: o aviso delas vem no lugar dos nomes.
  if (failing && ['suspended', 'unavailable'].includes(overview.state)) {
    return { title: m.mobile_memory_search_meaning(), description: failing };
  }
  return { title: m.mobile_memory_search_meaning(),
    description: memorySemanticDescription({ ...overview, enabled: true, available: true, profile: '', consent_id: '' }) };
}
