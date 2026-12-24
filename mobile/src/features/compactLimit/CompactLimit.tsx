import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { COMPACT_LIMIT, COMPACT_LIMIT_KEY, compactLimitEditable, compactPoint, getConfigForServer, isOwnMachine, patchConfigForServer, type RespostaPatchConfig } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { configError } from '../config/serverConfig';
import { StopSlider } from '../../ui/StopSlider';
import { Slider } from '../config/Slider';
import * as m from '@hangar/core/src/paraglide/messages';

/** Milhares de tokens por extenso: "600 mil", "1 milhão". */
export const tokensLabel = (thousands: number) =>
  (thousands === COMPACT_LIMIT.max ? m.compact_limit_million() : m.compact_limit_tokens({ n: String(thousands) }));

/** As paradas da barra curta; um limite gravado fora delas ganha a sua. */
const STOPS = [200, 400, 600, 800, COMPACT_LIMIT.max];
export const compactStops = (saved: number | null): (number | null)[] =>
  [null, ...[...new Set(saved === null ? STOPS : [...STOPS, saved])].sort((a, b) => a - b)];

const limitLabel = (limit: number | null) => (limit === null ? m.compact_limit_auto() : tokensLabel(limit));

/** O valor gravado; campo ausente é servidor mais antigo que este ajuste. */
function savedLimit(config: RespostaPatchConfig): number | null {
  const field = config?.campos?.[COMPACT_LIMIT_KEY];
  if (!field) throw new Error(m.compact_limit_unsupported());
  if (field.erro) throw new Error(field.erro);
  return typeof field.valor === 'number' ? field.valor : null;
}

/** Posso mudar o limite aqui: o servidor é meu e a sessão é das que o seguem. */
export const useCompactLimitEditable = (serverId: string | undefined, session: Parameters<typeof compactLimitEditable>[0]): boolean =>
  useServers((s) => s.servers.some((x) => x.id === serverId && isOwnMachine(x))) && compactLimitEditable(session);

export function TextButton({ label, onPress, disabled = false }: { label: string; onPress: () => void; disabled?: boolean }) {
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }}
      style={({ pressed }) => [styles.textButton, (pressed || disabled) && styles.dim]}>
      <Text style={styles.textButtonLabel}>{label}</Text>
    </Pressable>
  );
}

/** Título com o valor, o slider entre as pontas e o que o valor faz na prática. `title` sai na linha que já tem o seu. */
export function CompactLimitFace({ limit, contextK, title = true, children }: {
  limit: number | null; contextK?: number | null; title?: boolean; children: ReactNode;
}) {
  return (
    <View style={styles.face}>
      <View style={styles.between}>
        {title ? <Text style={styles.title}>{m.native_server_compact_limit()}</Text> : null}
        <Text style={styles.value}>{limitLabel(limit)}</Text>
      </View>
      {children}
      <View style={styles.between}>
        <Text style={styles.end}>{m.compact_limit_left()}</Text>
        <Text style={[styles.end, styles.right]}>{m.compact_limit_right()}</Text>
      </View>
      <Text style={styles.outcome}>
        {limit === null ? m.compact_limit_none() : m.compact_limit_real({ at: tokensLabel(compactPoint(limit, contextK)) })}
      </Text>
    </View>
  );
}

/** O slider com o valor ao vivo e o "Deixar o Claude escolher"; `null` = sem limite, com o slider na ponta de quem guarda mais. */
export function CompactLimitControl({ limit, contextK, title, disabled = false, onChange, action }: {
  limit: number | null; contextK?: number | null; title?: boolean; disabled?: boolean; onChange: (limit: number | null) => void; action?: ReactNode;
}) {
  const [moving, setMoving] = useState<number | null>(null);
  const shown = moving ?? limit;
  return (
    <CompactLimitFace limit={shown} contextK={contextK} title={title}>
      <Slider valor={limit ?? COMPACT_LIMIT.max} min={COMPACT_LIMIT.min} max={COMPACT_LIMIT.max} step={COMPACT_LIMIT.step}
        label={m.native_server_compact_limit()} disabled={disabled} onMove={setMoving}
        onChange={(v) => { setMoving(null); onChange(v); }} />
      <View style={styles.between}>
        <TextButton label={limit === null ? m.compact_limit_choose() : m.compact_limit_let_claude()} disabled={disabled}
          onPress={() => { setMoving(null); onChange(limit === null ? COMPACT_LIMIT.max : null); }} />
        {action}
      </View>
    </CompactLimitFace>
  );
}

type Saved = { status: 'loading' } | { status: 'error'; error: string } | { status: 'ready'; limit: number | null };

/** O limite do servidor da conversa, lido ao abrir. `onPick` avisa o valor mexido e ainda não salvo; `undefined` = nenhum.
 *  `short`: a barra de poucas paradas, para quem já mostra ao lado o que o valor faz. */
export function CompactLimitEditor({ serverId, contextK, onPick, short = false }: {
  short?: boolean; serverId: string; contextK?: number | null; onPick?: (limit: number | null | undefined) => void;
}) {
  const [saved, setSaved] = useState<Saved>({ status: 'loading' });
  const [picked, setPicked] = useState<number | null | undefined>(undefined);
  const [saving, setSaving] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState('');
  // O último Salvar falhou: o valor pode estar no servidor sem ter chegado a todas as contas, e segue podendo ser reenviado.
  const [undelivered, setUndelivered] = useState(false);
  // Resposta de uma leitura ou gravação que já não é a última, ou de tela fechada, não entra.
  const turn = useRef(0);

  // O cadastro muda de objeto ao guardar rota ou nome: lido na hora, isso não recarrega o editor aberto.
  const target = useCallback(() => useServers.getState().servers.find((x) => x.id === serverId), [serverId]);
  const load = useCallback(() => {
    const server = target();
    if (!server) return;
    const mine = ++turn.current;
    setSaved({ status: 'loading' });
    getConfigForServer(server)
      .then((config) => { const limit = savedLimit(config); if (mine === turn.current) setSaved({ status: 'ready', limit }); })
      .catch((e: unknown) => { if (mine === turn.current) setSaved({ status: 'error', error: configError(e) }); });
  }, [target]);
  useEffect(() => { load(); return () => { turn.current++; }; }, [load]);

  useEffect(() => {
    if (!done || !short) return;
    const timer = setTimeout(() => setDone(false), 900);
    return () => clearTimeout(timer);
  }, [done, short]);

  const pick = (limit: number | null) => { setPicked(limit); setDone(false); setError(''); onPick?.(limit); };

  if (saved.status === 'loading') return <Text style={styles.end}>{m.native_server_loading()}</Text>;
  if (saved.status === 'error') return (
    <View style={styles.face}>
      <Text accessibilityRole="alert" style={styles.error}>{saved.error}</Text>
      <TextButton label={m.native_server_retry()} onPress={load} />
    </View>
  );

  const limit = picked === undefined ? saved.limit : picked;
  const dirty = limit !== saved.limit;
  const save = () => {
    const server = target();
    if (!server || saving) return;
    const mine = ++turn.current;
    setSaving(true);
    setError('');
    patchConfigForServer(server, { [COMPACT_LIMIT_KEY]: limit })
      .then((config) => {
        const now = savedLimit(config);
        if (mine !== turn.current) return;
        setSaved({ status: 'ready', limit: now });
        setPicked(undefined);
        onPick?.(undefined);
        setUndelivered(false);
        setDone(true);
      })
      .catch(async (e: unknown) => {
        // Controle fechado com o Salvar no caminho: a falha ainda precisa chegar.
        if (mine !== turn.current) { (await import('../../ui/Toast')).toast.erro(configError(e)); return; }
        setError(configError(e));
        setUndelivered(true);
        // O limite pode ter valido no servidor sem chegar a todas as contas, e o Salvar compara com ele.
        getConfigForServer(server)
          .then((config) => { const now = savedLimit(config); if (mine === turn.current) setSaved({ status: 'ready', limit: now }); })
          .catch(() => { /* a falha ao salvar já está na tela */ });
      })
      .finally(() => { if (mine === turn.current) setSaving(false); });
  };

  const stops = compactStops(saved.limit);
  const action = dirty || undelivered ? (
    <Pressable onPress={save} disabled={saving} accessibilityRole="button" accessibilityState={{ disabled: saving, busy: saving }}
      style={({ pressed }) => [styles.save, (pressed || saving) && styles.dim]}>
      <Text style={styles.saveText}>{saving ? m.native_server_saving() : m.native_server_save()}</Text>
    </Pressable>
  ) : !done ? null : short ? <View style={styles.save}><Text accessibilityLiveRegion="polite" style={styles.saveText}>{m.tags_saved()}</Text></View>
    : <Text accessibilityLiveRegion="polite" style={styles.done}>{m.native_server_saved()}</Text>;

  return (
    <View>
      {short ? <>
        <StopSlider unset label={m.compact_limit_at()} stops={stops.map((it) => ({ id: String(it), label: limitLabel(it) }))} index={stops.indexOf(limit)}
          disabled={saving} onMove={(i) => onPick?.(stops[i] === saved.limit ? undefined : stops[i])} onChange={(i) => pick(stops[i])} />
        <View style={styles.short}><Text style={[styles.end, styles.grow]}>{m.compact_limit_everywhere()}</Text>{action}</View>
      </> : <CompactLimitControl limit={limit} contextK={contextK} disabled={saving} onChange={pick} action={action} />}
      {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  face: { gap: theme.base.space[1] },
  between: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[3] },
  short: { minHeight: 44, marginTop: theme.base.space[2], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  grow: { flex: 1 },
  title: { flexShrink: 1, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  value: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  end: { flexShrink: 1, fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  right: { textAlign: 'right' },
  outcome: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.text.secondary },
  textButton: { minHeight: 44, justifyContent: 'center' },
  textButtonLabel: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.accent.base },
  dim: { opacity: 0.6 },
  save: {
    minHeight: 44, paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center',
    backgroundColor: theme.tokens.accent.base,
  },
  saveText: { color: theme.ink.onAccent, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  done: { fontSize: theme.base.text.sm, color: theme.tokens.status.success },
  error: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.status.error },
}));
