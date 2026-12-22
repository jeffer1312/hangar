import { Pressable, Text } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { StyleSheet } from 'react-native-unistyles';
import { hasClaudeVersions, intlLocale, memorySemanticDescription, tildePath, type MemoryConfig, type MemoryConfigChange, type MemorySemanticOverview, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { usePalette } from '../assistant/AssistantPageParts';
import { ApiKeyPickerRow } from '../apiKeys/ApiKeyPickerRow';
import { TourAnchor } from '../tour/TourAnchor';
import { ClaudeModelSheet, claudeModelRows } from './ClaudeModel';
import { ChoiceSheet, useSheet } from './MemorySheets';
import { CLAUDE_BRAND, ChoiceTile, Foot, Grid2, Group, Row, RowIcon, Section, StateRow, Switch, Value } from './pageParts';
import { WRITERS, writerAvailable, writerMode, writerModels, writerOf, type WriterId } from './memoryPageModel';
import type { Load } from './useMemoryPage';

type Change = (patch: MemoryConfigChange) => Promise<boolean>;

const WRITER_TEXT: Record<WriterId, { name: () => string; hint: () => string }> = {
  dream_api: { name: m.mobile_memory_writer_anthropic, hint: m.mobile_memory_writer_anthropic_hint },
  openrouter: { name: m.mobile_memory_writer_openrouter, hint: m.mobile_memory_writer_openrouter_hint },
  claude: { name: m.mobile_memory_writer_claude, hint: m.mobile_memory_writer_local_hint },
  codex: { name: m.mobile_memory_writer_codex, hint: m.mobile_memory_writer_local_hint },
  session: { name: m.mobile_memory_writer_session, hint: m.mobile_memory_writer_session_hint },
  manual: { name: m.mobile_memory_writer_manual, hint: m.mobile_memory_writer_manual_hint },
};
// Logos de texto do mock; sessão e "ninguém" são ícones.
const WRITER_ICON: Record<WriterId, { glyph?: string; icon?: 'RotateCcw' | 'PenLine' }> = {
  dream_api: { glyph: 'A\\' }, openrouter: { glyph: 'OR' }, claude: { glyph: '✳' }, codex: { glyph: '◎' },
  session: { icon: 'RotateCcw' }, manual: { icon: 'PenLine' },
};

function ConfigState({ title, config, onRetry }: { title: string; config: Load<MemoryConfig>; onRetry: () => void }) {
  return <Section title={title}>
    {config.kind === 'error' ? <StateRow error text={config.text} retryLabel={m.lista_tentar_novamente()} onRetry={onRetry} />
      : <StateRow text={m.comum_carregando()} />}
  </Section>;
}

/** "Quem anota": seis blocos de escolha e, embaixo, o modelo de quem anota agora (com o esforço, no Claude). */
export function MemoryWriterBlock({ config, busy, change, onRetry }: { config: Load<MemoryConfig>; busy: boolean; change: Change; onRetry: () => void }) {
  const sheet = useSheet<true>();
  const picker = useSheet<'model' | 'effort'>();
  const title = m.mobile_memory_writer();
  if (config.kind !== 'ok') return <ConfigState title={title} config={config} onRetry={onRetry} />;
  const data = config.data;
  const current = writerOf(data.summary);
  const models = writerModels(data);
  const model = data.effective_summary_model ?? data.summary_model ?? '';
  const name = WRITER_TEXT[current].name();
  const claude = current === 'claude' && models && hasClaudeVersions(models) ? {
    options: models, model, effort: data.summary_effort, picker,
    modelTitle: m.mobile_memory_writer_model({ name }), effortTitle: m.mobile_memory_writer_effort({ name }),
  } : null;
  return (
    <Section title={title}>
      <Grid2>
        {WRITERS.map((id) => {
          const checked = id === current;
          return <ChoiceTile key={id} title={WRITER_TEXT[id].name()} description={WRITER_TEXT[id].hint()} checked={checked}
            disabled={busy || (!checked && !writerAvailable(id, data))}
            icon={<RowIcon glyph={WRITER_ICON[id].glyph} icon={WRITER_ICON[id].icon} color={id === 'claude' ? CLAUDE_BRAND : undefined} />}
            onPress={() => { if (!checked) void change({ enabled: data.enabled, summary: writerMode(id) }); }} />;
        })}
      </Grid2>
      {claude ? <>
        <Group style={styles.below}>{claudeModelRows({ ...claude, busy })}</Group>
        <ClaudeModelSheet {...claude} defaultModel="haiku" onChange={(patch) => void change({ enabled: data.enabled,
          ...(patch.model === undefined ? {} : { summary_model: patch.model }), ...(patch.effort === undefined ? {} : { summary_effort: patch.effort }) })} />
      </> : models && (models.length || model) ? <Group style={styles.below}>
        <Row title={m.mobile_memory_writer_model({ name })} chevron disabled={busy || !models.length} right={<Value text={model || '—'} />}
          onPress={() => sheet.show(true)} />
      </Group> : null}
      {sheet.value ? <ChoiceSheet open={sheet.open} onClose={sheet.close} onGone={sheet.gone} title={m.mobile_memory_writer_model({ name })}
        options={[{ id: '', title: m.mobile_memory_model_default(), selected: !data.summary_model },
          ...(models ?? []).map((o) => ({ id: o.id, title: o.label, selected: o.id === data.summary_model }))]}
        onPick={(id) => void change({ enabled: data.enabled, summary_model: id })} /> : null}
    </Section>
  );
}

/** "Como os agentes buscam": dois blocos (palavras ou sentido), a chave do OpenRouter e o primeiro pedido. */
export function MemorySearchBlock({ server, config, semantic: overview, busy, change, onRetry }: {
  server: Server; config: Load<MemoryConfig>; semantic?: MemorySemanticOverview; busy: boolean; change: Change; onRetry: () => void;
}) {
  const title = m.mobile_memory_search();
  if (config.kind !== 'ok') return <ConfigState title={title} config={config} onRetry={onRetry} />;
  const data = config.data;
  const semantic = data.semantic === true;
  const available = semantic || data.semantic_available === true;
  return (
    <TourAnchor id="settings-memory-semantic"><Section title={title}>
      <Grid2>
        <ChoiceTile title={m.mobile_memory_search_words()} description={m.mobile_memory_search_words_hint()} checked={!semantic} disabled={busy}
          onPress={() => { if (semantic) void change({ enabled: true, semantic: false }); }} />
        <ChoiceTile title={m.mobile_memory_search_meaning()} description={m.mobile_memory_search_meaning_hint()} checked={semantic} disabled={busy}
          onPress={() => {
            if (semantic) return;
            if (!available) { toast.erro(m.memory_search_needs_key()); return; }
            void change({ enabled: true, semantic: true });
          }} />
      </Grid2>
      <Group style={styles.below}>
        <ApiKeyPickerRow page leading={<RowIcon glyph="OR" />} server={server} feature="memory_semantic" title={m.api_keys_semantic_key_label()}
          description="" noneLabel={m.api_keys_semantic_disabled()} disabled={busy} onChanged={onRetry} />
        {semantic && overview ? <SemanticState overview={overview} /> : null}
        {semantic ? <TourAnchor id="settings-memory-first-prompt"><Row title={m.mobile_memory_first_prompt()}
          right={<Switch value={data.first_prompt === true} label={m.mobile_memory_first_prompt()} disabled={busy}
            onChange={(first_prompt) => void change({ enabled: true, first_prompt })} />} /></TourAnchor> : null}
      </Group>
      {semantic && !data.semantic_available ? <Foot>{m.memory_search_key_missing()}</Foot> : null}
    </Section></TourAnchor>
  );
}

/** Como está a busca pelo sentido: preparando (N de M) ou o problema; pronta ou desligada não ocupa linha. */
function SemanticState({ overview }: { overview: MemorySemanticOverview }) {
  if (overview.state === 'ready' || overview.state === 'off') return null;
  const locale = intlLocale();
  if (overview.state === 'indexing') {
    return <Row title={m.mobile_memory_semantic_preparing()}
      description={m.mobile_memory_semantic_progress({ indexed: overview.indexed.toLocaleString(locale), total: overview.total.toLocaleString(locale) })} />;
  }
  return <Row title={m.mobile_memory_search_meaning()} description={memorySemanticDescription({ ...overview, enabled: true, available: true, profile: '', consent_id: '' })} />;
}

/** "Onde ficam os arquivos": a pasta das notas e o Copiar. */
export function MemoryFilesBlock({ dir }: { dir: string }) {
  const p = usePalette();
  const copy = () => {
    Clipboard.setStringAsync(dir).then(() => toast.ok(m.mobile_memory_copied()), () => toast.erro(m.erro_desconhecido()));
  };
  return (
    <Section title={m.mobile_memory_files()}>
      <Group>
        <Row icon="Folder" title={tildePath(dir)} description={m.mobile_memory_files_hint()}
          right={<Pressable onPress={copy} hitSlop={12} accessibilityRole="button" accessibilityLabel={m.mobile_memory_copy_path()}>
            <Text style={[styles.link, { color: p.acc2 }]}>{m.mobile_memory_copy()}</Text>
          </Pressable>} />
      </Group>
    </Section>
  );
}

const styles = StyleSheet.create((theme) => ({
  below: { marginTop: theme.base.space[2] },
  link: { fontSize: theme.base.text.xs },
}));
