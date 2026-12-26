import { useCallback, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Text, TextInput, View } from 'react-native';
import { useFocusEffect } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  getTranscriptionModels, intlLocale, measuredDaysAgo, measureTranscriptionModel, parseTranscriptionProviders, selectTranscriptionModel,
  sortTranscriptionModels, splitTranscriptionModels,
  type TranscriptionMeasure, type TranscriptionModel, type TranscriptionModelOrder, type TranscriptionModels as Catalog,
} from '@hangar/core';
import { BlockHead, Box, Disclosure, Muted, useInputStyle } from './ServerConfigParts';
import { Pill } from './PageHeader';
import { Segmented } from './Segmented';
import { useSettingsColors } from './colors';
import { PROVIDERS, configError, textOf, type ServerConfig } from './serverConfig';
import { TourAnchor } from '../tour/TourAnchor';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

const decimal = (value: number, digits: number) =>
  value.toLocaleString(intlLocale(), { minimumFractionDigits: digits, maximumFractionDigits: digits });
const seconds = (ms: number) => `${decimal(ms / 1000, 1)} s`;

function priceText(price: number | null): string {
  if (price === null) return m.transcription_models_no_price();
  if (price === 0) return m.transcription_models_free();
  return `US$ ${decimal(price, 2)}/h`;
}

function dayText(at: number): string {
  const days = measuredDaysAgo(at);
  return days === 0 ? m.transcription_models_today() : days === 1 ? m.transcription_models_yesterday() : m.transcription_models_days_ago({ n: days });
}

/** `failed` só vale até a próxima medida; a anterior continua guardada no servidor. */
const timeText = (measured: TranscriptionMeasure | null, failed: boolean) => (failed ? m.transcription_models_measure_failed()
  : measured ? `${dayText(measured.at)} · ${seconds(measured.ms)}` : m.transcription_models_unmeasured());

export interface ModelsAnswer { hasRoute: boolean; legacyModel: boolean }

/**
 * Modelo do serviço de transcrição ativo: o toque grava na hora, fora do Salvar. `onAnswer`: `hasRoute` diz se o
 * servidor conhece a lista, e `legacyModel`, que ela não serviu e a página mostra o campo de texto.
 */
export function TranscriptionModels({ cfg, onAnswer }: { cfg: ServerConfig; onAnswer: (answer: Partial<ModelsAnswer>) => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const input = useInputStyle();
  const server = cfg.server;
  const [data, setData] = useState<Catalog | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [pending, setPending] = useState<string | null>(null);
  const [measures, setMeasures] = useState<Record<string, TranscriptionMeasure>>({});
  const [failed, setFailed] = useState<Record<string, boolean>>({});
  // `ids` guarda a ordem de quando começou: as linhas só trocam de lugar no fim.
  const [run, setRun] = useState<{ ids: string[]; at: number; stopping: boolean } | null>(null);
  const [order, setOrder] = useState<TranscriptionModelOrder>('fastest');
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  // Muda ao trocar de servidor ou de serviço: a resposta do outro é descartada.
  const gen = useRef(0);
  const loadSeq = useRef(0);
  const stop = useRef(false);
  const loaded = useRef(false);

  const active = parseTranscriptionProviders(cfg.fields[PROVIDERS]?.valor)[0];
  const configured = active ? active.model : textOf(cfg.fields.transcription_model?.valor);
  const service = JSON.stringify(active ? [active.id, active.kind, active.base_url, active.api_key, active.api_key_id]
    : [cfg.fields.transcription_base_url?.valor, cfg.fields.groq_api_key?.valor]);
  const known = useRef(configured);

  const load = (refresh = false) => {
    if (!server) return;
    const g = gen.current;
    const seq = ++loadSeq.current;
    const current = () => g === gen.current && seq === loadSeq.current;
    setLoading(true);
    setError('');
    getTranscriptionModels(server, refresh)
      .then((next) => { if (!current()) return; loaded.current = true; setData(next); onAnswer({ hasRoute: true, legacyModel: !next.provider }); })
      .catch((e: unknown) => {
        if (!current()) return;
        const status = (e as { status?: number } | null)?.status;
        if (status === 404 || status === 405) { setData(null); onAnswer({ hasRoute: false, legacyModel: true }); return; }
        setError(configError(e));
        if (!loaded.current) onAnswer({ ...(status ? { hasRoute: true } : {}), legacyModel: true });
        setData((d) => d && { ...d, stale: true, stale_code: status ? 'error' : 'network' });
      })
      .finally(() => { if (current()) setLoading(false); });
  };

  useEffect(() => {
    known.current = configured;
    loaded.current = false;
    setData(null);
    setPending(null);
    setMeasures({});
    setFailed({});
    setRun(null);
    load();
    return () => { gen.current++; };
  }, [server?.id, server?.baseUrl, server?.token, service]);

  // Modelo mudado pelo Salvar da página; o trocado aqui já está em `known`.
  useEffect(() => {
    if (configured === known.current) return;
    known.current = configured;
    load();
  }, [configured]);

  // Outra tela por cima não desmonta esta: a medição para depois do pedido atual.
  useFocusEffect(useCallback(() => () => { stop.current = true; }, []));

  const locked = cfg.saving || cfg.externalBusy;

  const choose = (model: string) => {
    if (!server || !data?.provider || locked || model === data.selected) return;
    const g = gen.current;
    haptic.selection();
    setPending(model);
    // Segura o Salvar e a releitura da página enquanto o servidor grava.
    cfg.setExternalBusy(true);
    selectTranscriptionModel(server, model, data.provider.id)
      .then((next) => {
        if (g !== gen.current) return;
        loadSeq.current++;
        setLoading(false);
        known.current = model;
        setData(next);
        cfg.modelStored(next.provider?.id ?? '', model);
      })
      .catch((e: unknown) => {
        if (g !== gen.current) return;
        if ((e as { code?: string } | null)?.code !== 'erro_transcription_provider_changed') {
          toast.erro(`${m.transcription_models_select_failed()} ${configError(e)}`);
          return;
        }
        toast.erro(m.transcription_models_select_failed());
        // A fila da página também ficou velha; a releitura espera o `setExternalBusy(false)` e traz a lista junto.
        cfg.reload();
      })
      .finally(() => {
        if (g !== gen.current) return;
        setPending(null);
        cfg.setExternalBusy(false);
      });
  };

  const measure = async (ids: string[]) => {
    if (!server || run || ids.length === 0) return;
    const g = gen.current;
    stop.current = false;
    let failure = '';
    for (let at = 0; at < ids.length && !stop.current; at++) {
      const id = ids[at];
      setRun({ ids, at, stopping: false });
      try {
        const { ms, at: when } = await measureTranscriptionModel(server, id);
        if (g !== gen.current) return;
        setMeasures((old) => ({ ...old, [id]: { ms, at: when } }));
        setFailed((old) => ({ ...old, [id]: false }));
      } catch (e) {
        if (g !== gen.current) return;
        failure = configError(e);
        // Sem status, quem não respondeu foi o Hangar, não o modelo.
        if (!(e as { status?: number } | null)?.status) break;
        setFailed((old) => ({ ...old, [id]: true }));
      }
    }
    setRun(null);
    if (failure) toast.erro(failure);
    else haptic.success();
  };

  if (!data) {
    if (loading) return <><BlockHead title={m.transcription_models_title()} /><Muted>{m.native_server_loading()}</Muted></>;
    if (!error) return null;
    return (
      <>
        <BlockHead title={m.transcription_models_title()} />
        <Retry text={`${m.transcription_models_offline_empty()} ${error}`} onPress={() => load(true)} />
      </>
    );
  }
  // No Whisper local o modelo é um arquivo, escolhido no cartão do serviço.
  if (!data.provider || data.provider.kind === 'whisper_cpp') return null;

  const latest = (id: string, saved: TranscriptionMeasure | null) => (measures[id] && measures[id].at >= (saved?.at ?? 0) ? measures[id] : saved);
  const running = run ? run.ids[run.at] : null;

  if (!data.listed) {
    const providerId = data.provider.id;
    const queue = parseTranscriptionProviders(cfg.current(PROVIDERS));
    const item = active ? queue.find((p) => p.id === providerId) : undefined;
    const typed = active ? item?.model ?? '' : textOf(cfg.current('transcription_model'));
    const target = typed.trim() || data.selected;
    const saved = data.models.find((x) => x.id === target)?.measured ?? null;
    return (
      <>
        <BlockHead title={m.transcription_models_title()} help={m.transcription_models_no_list()} />
        <Box>
          <View style={styles.typed}>
            <TextInput {...input} accessibilityLabel={m.transcription_models_title()} placeholder={data.selected} autoCapitalize="none" autoCorrect={false}
              editable={active ? !!item : 'transcription_model' in cfg.fields} value={typed}
              onChangeText={(model) => {
                if (active) cfg.stage(PROVIDERS, queue.map((p) => (p.id === providerId ? { ...p, model } : p)));
                else cfg.stage('transcription_model', model);
              }} />
            <View style={styles.typedLine}>
              {running ? <Running /> : (
                <Text accessibilityLiveRegion="polite" style={[styles.quiet, { color: failed[target] ? theme.tokens.status.error : c.muted }]}>
                  {timeText(latest(target, saved), !!failed[target])}
                </Text>
              )}
              <Pill label={m.transcription_models_measure()} disabled={!!run || !target} onPress={() => void measure([target])} />
            </View>
          </View>
        </Box>
      </>
    );
  }

  const selected = pending ?? data.selected;
  const { main, others } = splitTranscriptionModels(data.models.map((x) => ({ ...x, measured: failed[x.id] ? null : latest(x.id, x.measured) })), selected);
  const offline = data.stale && data.stale_code === 'network';
  const place = (id: string) => { const i = run!.ids.indexOf(id); return i < 0 ? run!.ids.length : i; };
  const shown = run ? [...main].sort((a, b) => place(a.id) - place(b.id)) : sortTranscriptionModels(main, order);
  const wanted = query.trim().toLowerCase();
  const found = open ? sortTranscriptionModels(others, order).filter((x) => `${x.name} ${x.id}`.toLowerCase().includes(wanted)) : [];
  const help = run ? `${m.transcription_models_measuring_progress({ n: run.at + 1, total: run.ids.length })} ${m.transcription_models_price_note()}`
    : offline ? m.transcription_models_price_note() : `${m.transcription_models_price_note()} ${m.transcription_models_help()}`;
  const rows = (list: TranscriptionModel[]) => (
    <View accessibilityRole="radiogroup" accessibilityLabel={m.transcription_models_title()}>
      <Box>
        {list.map((x) => (
          <ModelRow key={x.id} model={x} selected={x.id === selected} running={x.id === running} failed={!!failed[x.id]}
            disabled={locked} onPress={() => choose(x.id)} />
        ))}
      </Box>
    </View>
  );

  return (
    <>
      <TourAnchor id="transcription-models">
        <BlockHead title={m.transcription_models_title()} help={help} right={run ? (
          <Pill label={m.transcription_models_stop()} disabled={run.stopping}
            onPress={() => { stop.current = true; setRun((r) => r && { ...r, stopping: true }); }} />
        ) : <Pill label={m.transcription_models_measure()} disabled={offline} onPress={() => void measure(shown.map((x) => x.id))} />} />
      </TourAnchor>
      {data.stale ? <Retry text={offline ? m.transcription_models_offline() : m.transcription_models_outdated()} disabled={loading} onPress={() => load(true)} /> : null}
      <Segmented options={[{ v: 'fastest', label: m.transcription_models_fastest() }, { v: 'cheapest', label: m.transcription_models_cheapest() }]}
        value={order} label={m.transcription_models_title()} disabled={!!run} onChange={(v) => { haptic.selection(); setOrder(v); }} />
      {rows(shown)}
      {others.length ? (
        <Disclosure vertical open={open} label={open ? m.transcription_models_fewer() : m.transcription_models_others({ n: others.length })}
          onChange={(v) => { setOpen(v); setQuery(''); }} />
      ) : null}
      {others.length && open ? (
        <>
          <TextInput {...input} accessibilityLabel={m.transcription_models_search()} placeholder={m.transcription_models_search()}
            autoCapitalize="none" autoCorrect={false} value={query} onChangeText={setQuery} />
          {found.length ? rows(found) : <Muted>{m.transcription_models_search_empty()}</Muted>}
        </>
      ) : null}
    </>
  );
}

export function ModelRow({ model, selected, running, failed, disabled, onPress }: {
  model: TranscriptionModel; selected: boolean; running: boolean; failed: boolean; disabled: boolean; onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const { measured } = model;
  const price = priceText(model.price_per_hour);
  const time = running ? m.transcription_models_measuring() : timeText(measured, failed);
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="radio" accessibilityState={{ selected, checked: selected, disabled }}
      accessibilityLabel={`${model.name}, ${time}, ${price}`}
      style={({ pressed }) => [styles.row, { borderTopColor: c.border, backgroundColor: selected ? c.accentDim : pressed ? c.hover : 'transparent' }]}>
      <View style={styles.names}>
        <Text numberOfLines={1} style={[styles.name, { color: c.text }]}>{model.name}</Text>
        {model.id !== model.name ? <Text numberOfLines={1} style={[styles.small, { color: c.muted }]}>{model.id}</Text> : null}
      </View>
      <View style={styles.values}>
        {running ? <Running /> : measured ? (
          <Text style={[styles.quiet, { color: c.muted }]}>
            {dayText(measured.at)} · <Text style={[styles.name, styles.digits, { color: c.text }]}>{seconds(measured.ms)}</Text>
          </Text>
        ) : <Text style={[styles.quiet, { color: failed ? theme.tokens.status.error : c.muted }]}>{time}</Text>}
        <Text style={[styles.small, styles.digits, { color: c.muted }]}>{price}</Text>
      </View>
      <View style={styles.check}>{selected ? <Icon name="Check" size={18} color={c.accent} /> : null}</View>
    </Pressable>
  );
}

function Running() {
  const c = useSettingsColors();
  return (
    <View style={styles.running}>
      <ActivityIndicator size="small" color={c.accentText} />
      <Text style={[styles.quiet, { color: c.accentText }]}>{m.transcription_models_measuring()}</Text>
    </View>
  );
}

function Retry({ text, onPress, disabled }: { text: string; onPress: () => void; disabled?: boolean }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.retry}>
      <Text accessibilityRole="alert" style={[styles.retryText, { color: theme.tokens.status.error }]}>{text}</Text>
      <Pill label={m.transcription_models_retry()} disabled={disabled} onPress={onPress} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  row: {
    minHeight: 60, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderTopWidth: 1,
    paddingVertical: theme.base.space[2], paddingLeft: theme.base.space[4], paddingRight: theme.base.space[3],
  },
  names: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  values: { alignItems: 'flex-end', gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  small: { fontSize: theme.base.text.xxs },
  quiet: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.normal },
  digits: { fontVariant: ['tabular-nums'] },
  check: { width: 18 },
  running: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  typed: { paddingVertical: theme.base.space[3], paddingHorizontal: theme.base.space[4], gap: theme.base.space[2] },
  typedLine: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  retry: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[1] },
  retryText: { flex: 1, fontSize: theme.base.text.xs, lineHeight: 18 },
}));
