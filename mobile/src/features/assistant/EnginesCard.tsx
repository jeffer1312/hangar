import type { ReactNode } from 'react';
import { Text, View } from 'react-native';
import { MenuView } from '@react-native-menu/menu';
import Animated, { FadeOut, LinearTransition, withTiming, type EntryExitAnimationFunction } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import {
  ASSISTANT_ENGINES_MAX, errorText, getAntigravityAccountsForServer, getCodexAccountsForServer, listClaudeConfigsForServer, modelOptionsForServer, providerName,
  type AssistantEngineSlot, type ModelOption, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { haptic } from '../../ui/haptics';
import { Tap, usePalette } from './AssistantPageParts';
import { MONO } from '../../theme/scale';
import { useLoaded } from './suggestionData';
import { useTourAnchor } from '../tour/TourAnchor';

type Provider = AssistantEngineSlot['provider'];
/** Uma conta que a lista pode levar; a padrão de cada motor é `account: null`, como no `EngineSlot`. */
export interface EngineChoice { provider: Provider; account: string | null; label: string; signedIn: boolean | null }

const key = (provider: Provider, account: string | null) => `${provider}\u001f${account ?? ''}`;
const serverKey = (server: Server) => `${server.id}\n${server.baseUrl}`;

/** As contas das três rotas, no formato do `EngineSlot`, e o erro de cada rota que não respondeu. */
export async function loadEngineChoices(server: Server): Promise<{ choices: EngineChoice[]; failed: string[] }> {
  // Uma lista que falha não esconde as outras, e o erro dela aparece no menu.
  const [c, x, a] = await Promise.allSettled([
    listClaudeConfigsForServer(server), getCodexAccountsForServer(server), getAntigravityAccountsForServer(server),
  ]);
  if (c.status === 'rejected' && x.status === 'rejected' && a.status === 'rejected') throw c.reason;
  const claude = c.status === 'fulfilled' ? c.value : [];
  const codex = x.status === 'fulfilled' ? x.value : [];
  const agy = a.status === 'fulfilled' ? a.value : { instalado: false, contas: [] };
  const standard = m.assistant_engines_default();
  const failed = ([['claude', c], ['codex', x], ['antigravity', a]] as const)
    .flatMap(([provider, r]) => (r.status === 'rejected' ? [`${providerName(provider)}: ${errorText(r.reason)}`] : []));
  const choices = [
    ...claude.map((c): EngineChoice => ({ provider: 'claude', account: c.active ? null : c.path, label: c.active ? standard : c.label, signedIn: null })),
    ...codex.map((c): EngineChoice => ({
      provider: 'codex', account: c.is_default ? null : c.id, label: c.is_default ? standard : c.name,
      signedIn: c.auth?.status === 'connected' ? true : c.auth?.status === 'disconnected' ? false : null,
    })),
    ...agy.contas.map((c): EngineChoice => ({ provider: 'antigravity', account: c.padrao ? null : c.id, label: c.padrao ? standard : c.id, signedIn: c.logado })),
  ];
  return { choices, failed };
}

const loadModels = async (server: Server, provider: Provider, account: string | null): Promise<ModelOption[]> =>
  (await modelOptionsForServer(server, provider, null, provider === 'claude' ? account : null, provider === 'claude' ? null : account)).models;

// A linha nova desce 6 pt aparecendo; trocar de lugar desliza pelo layout.
const rowIn: EntryExitAnimationFunction = () => {
  'worklet';
  return { initialValues: { opacity: 0, transform: [{ translateY: -6 }] },
    animations: { opacity: withTiming(1, { duration: 260 }), transform: [{ translateY: withTiming(0, { duration: 260 }) }] } };
};

/** O miolo de "Onde ele pensa": automático (com o modelo do Claude) ou a lista em ordem das contas. */
export function EnginesSection({ server, engines, save, claudeModel, claudeModelId }: {
  server: Server; engines: AssistantEngineSlot[]; save: (next: AssistantEngineSlot[]) => void; claudeModel: ReactNode; claudeModelId: string;
}) {
  const p = usePalette();
  const anchor = useTourAnchor('settings-assistant-engines');
  const choices = useLoaded(`engines\n${serverKey(server)}`, () => loadEngineChoices(server));
  const auto = engines.length === 0;
  const list = choices.status === 'ok' ? choices.data.choices : [];
  const failed = choices.status === 'ok' ? choices.data.failed : [];
  const present = new Set(engines.map((e) => key(e.provider, e.account)));
  const available = list.filter((c) => !present.has(key(c.provider, c.account)));
  const full = engines.length >= ASSISTANT_ENGINES_MAX;
  const mode = (toAuto: boolean) => {
    if (toAuto === auto) return;
    haptic.selection();
    // A lista nasce com o que a ordem automática já fazia primeiro: a Claude padrão, no modelo escolhido.
    save(toAuto ? [] : [{ provider: 'claude', account: null, model: claudeModelId }]);
  };
  return (
    <View ref={anchor.ref} collapsable={false} onLayout={anchor.onLayout}>
      <View style={[styles.seg, { backgroundColor: p.canvas, borderColor: p.line }]}>
        {([[true, m.assistant_engines_auto_tab()], [false, m.assistant_engines_list_tab()]] as const).map(([toAuto, label]) => {
          const on = auto === toAuto;
          return <View key={label} style={styles.segCell}>
            <Tap onPress={() => mode(toAuto)} selected={on} label={label} style={[styles.segBtn, on && { backgroundColor: p.s3, borderColor: p.line2 }]}>
              <Text style={[styles.segText, { color: on ? p.ink : p.sub }]}>{label}</Text>
            </Tap>
          </View>;
        })}
      </View>
      {auto ? <Animated.View entering={rowIn} key="auto">
        <Text style={[styles.auto, { color: p.sub, borderColor: p.line2 }]}>{m.assistant_engines_auto()}</Text>
        <Text style={[styles.label, { color: p.ter }]}>{m.assistant_engines_claude_model()}</Text>
        {claudeModel}
      </Animated.View> : <View key="list" style={styles.list}>
        {engines.map((slot, i) => <EngineRow key={key(slot.provider, slot.account)} server={server} slot={slot} index={i} engines={engines} save={save}
          choice={list.find((c) => c.provider === slot.provider && c.account === slot.account)} />)}
        <View style={styles.addRow}>
          <MenuView title={m.assistant_engines_add()}
            actions={[...available.map((c) => ({ id: key(c.provider, c.account), title: `${providerName(c.provider)} · ${c.label}` })),
              ...failed.map((text, i) => ({ id: `failed:${i}`, title: text, attributes: { disabled: true } })),
              ...(available.length || failed.length ? []
                : [{ id: 'none', title: choices.status === 'loading' ? m.comum_carregando() : choices.status === 'error' ? choices.error : m.assistant_engines_add_none(), attributes: { disabled: true } }])]}
            onPressAction={({ nativeEvent }) => {
              const c = available.find((x) => key(x.provider, x.account) === nativeEvent.event);
              if (!c || full) return;
              haptic.selection();
              save([...engines, { provider: c.provider, account: c.account, model: '' }]);
            }}>
            {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
            <View accessible accessibilityRole="button" accessibilityLabel={m.assistant_engines_add()} style={styles.touch}>
              <View style={[styles.pill, { backgroundColor: p.s2, borderColor: p.line2, opacity: full ? 0.4 : 1 }]}>
                <Icon name="Plus" size={14} color={p.sub} />
                <Text style={[styles.pillText, { color: p.ink }]}>{m.assistant_engines_add()}</Text>
              </View>
            </View>
          </MenuView>
          <Text style={[styles.count, { color: p.ter }]}>
            {m.assistant_engines_count({ n: String(engines.length), max: String(ASSISTANT_ENGINES_MAX) })}
          </Text>
        </View>
      </View>}
    </View>
  );
}

function EngineRow({ server, slot, index, engines, save, choice }: {
  server: Server; slot: AssistantEngineSlot; index: number; engines: AssistantEngineSlot[]; save: (next: AssistantEngineSlot[]) => void;
  choice?: EngineChoice;
}) {
  const p = usePalette();
  const models = useLoaded(`engine-models\n${slot.provider}\n${slot.account ?? ''}\n${serverKey(server)}`, () => loadModels(server, slot.provider, slot.account));
  const options = [{ id: '', label: m.assistant_engines_model_default() },
    ...(models.status === 'ok' ? models.data.map((o) => ({ id: o.id, label: o.name ?? o.id })) : [])];
  const current = options.find((o) => o.id === slot.model)?.label ?? slot.model;
  const account = choice?.label ?? slot.account ?? m.assistant_engines_default();
  const chip: EngineChip = choice?.signedIn === false ? { text: m.assistant_engines_signed_out(), color: p.danger }
    : slot.provider === 'antigravity' ? { text: m.assistant_engines_cards(), color: p.acc2 } : null;
  const move = (to: number) => {
    const next = [...engines];
    [next[index], next[to]] = [next[to], next[index]];
    save(next);
  };
  const steps = [
    ...(index > 0 ? [{ id: 'up', title: m.assistant_engines_up() }] : []),
    ...(index < engines.length - 1 ? [{ id: 'down', title: m.assistant_engines_down() }] : []),
    { id: 'remove', title: m.assistant_engines_remove(), attributes: { destructive: true } },
  ];
  return (
    <Animated.View entering={rowIn} exiting={FadeOut.duration(180)} layout={LinearTransition.duration(260)}>
      <EngineRowView index={index} provider={slot.provider} account={account} chip={chip}
        model={<MenuView title={providerName(slot.provider)}
          actions={[...options.map((o) => ({ id: `m:${o.id}`, title: o.label, state: (o.id === slot.model ? 'on' : 'off') as 'on' | 'off' })),
            ...(models.status === 'loading' ? [{ id: 'loading', title: m.comum_carregando(), attributes: { disabled: true } }] : []),
            ...(models.status === 'error' ? [{ id: 'error', title: models.error, attributes: { disabled: true } }] : [])]}
          onPressAction={({ nativeEvent }) => {
            const id = nativeEvent.event.startsWith('m:') ? nativeEvent.event.slice(2) : null;
            if (id === null || id === slot.model) return;
            haptic.selection();
            save(engines.map((e, i) => (i === index ? { ...e, model: id } : e)));
          }}>
          <View accessible accessibilityRole="button" accessibilityLabel={`${providerName(slot.provider)}: ${current}`} style={styles.touch}>
            <ModelPill text={current} />
          </View>
        </MenuView>}
        right={<MenuView title={`${providerName(slot.provider)} · ${account}`} actions={steps}
          onPressAction={({ nativeEvent }) => {
            haptic.selection();
            if (nativeEvent.event === 'up') move(index - 1);
            else if (nativeEvent.event === 'down') move(index + 1);
            else if (nativeEvent.event === 'remove') save(engines.filter((_, i) => i !== index));
          }}>
          <View accessible accessibilityRole="button" accessibilityLabel={m.assistant_engines_remove()} style={styles.more}>
            <Icon name="Ellipsis" size={18} color={p.sub} />
          </View>
        </MenuView>} />
    </Animated.View>
  );
}

export type EngineChip = { text: string; color: string } | null;

/** A pílula do modelo da linha; a animação da novidade mostra a mesma, só leitura. */
export function ModelPill({ text }: { text: string }) {
  const p = usePalette();
  return (
    <View style={[styles.pill, { backgroundColor: p.canvas, borderColor: p.line2 }]}>
      <Text numberOfLines={1} style={[styles.pillText, { color: p.ink }]}>{text}</Text>
      <Icon name="ChevronDown" size={14} color={p.sub} />
    </View>
  );
}

/** A linha de uma conta em "Onde ele pensa". `glow` acende a borda e o fundo na cor da marca: a animação da novidade
 *  desenha a mesma linha com a vez da rodada. */
export function EngineRowView({ index, provider, account, model, chip, right, glow }: {
  index: number; provider: Provider; account: string; model: ReactNode; chip: EngineChip; right?: ReactNode; glow?: string | null;
}) {
  const p = usePalette();
  return (
    <View style={[styles.row, { backgroundColor: glow ? `${glow}14` : p.s2, borderColor: glow ?? p.line }]}>
      <Text style={[styles.n, { color: p.ter }]}>{index + 1}</Text>
      <ProviderGlyph provider={provider} size={30} />
      <View style={styles.texts}>
        <View style={styles.nameLine}>
          <Text style={[styles.name, { color: p.ink }]}>{providerName(provider)}</Text>
          {chip ? <Text style={[styles.chip, { color: chip.color, borderColor: chip.color, backgroundColor: `${chip.color}1f` }]}>{chip.text}</Text> : null}
        </View>
        <Text numberOfLines={1} style={[styles.account, { color: p.sub }]}>{account}</Text>
        {model}
      </View>
      {right}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  seg: { flexDirection: 'row', gap: theme.base.space[0.5], padding: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.sm },
  segCell: { flex: 1 },
  segBtn: { minHeight: 32, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: 'transparent' },
  segText: { fontSize: theme.base.text.xs },
  auto: { marginTop: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderStyle: 'dashed', borderRadius: theme.base.radius.md,
    fontSize: theme.base.text.xxs, lineHeight: 17 },
  label: { marginTop: theme.base.space[3], marginBottom: theme.base.space[1.5], fontSize: theme.base.text.xxs },
  list: { marginTop: theme.base.space[3], gap: theme.base.space[2] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[2], paddingRight: theme.base.space[1],
    paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.md },
  n: { width: 14, fontSize: theme.base.text.xxs, textAlign: 'center' },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  nameLine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexWrap: 'wrap' },
  name: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  account: { fontSize: theme.base.text.xxs, fontFamily: MONO },
  chip: { fontSize: theme.base.text.xxs, paddingHorizontal: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.full, overflow: 'hidden' },
  touch: { paddingVertical: theme.base.space[1], alignSelf: 'flex-start' },
  pill: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[3], minHeight: 30, maxWidth: 220 },
  pillText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, flexShrink: 1 },
  more: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  addRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  count: { fontSize: theme.base.text.xxs },
}));
