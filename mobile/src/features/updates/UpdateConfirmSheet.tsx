import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { forClient, getAtualizacaoEm, getUpdateNotesEm, type ClientUpdateNotes, type Server, type UpdateMode, type UpdateWarning } from '@hangar/core';
import { useSettingsColors } from '../config/colors';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Notice } from '../machines/parts';
import { UpdateRow, UpdateSummary, checkText, checkTone } from '../machines/UpdateAllRows';
import { NewsSections, PrimaryButton, SheetHeader, styles, useNewsTones, useSmallMarkdown } from './WhatsNewSheet';
import { ScrollWatch, useScrollWatch } from '../../ui/onScreen';
import { type ConfirmRequest, type MachineChecks, type UpdateAcceptances } from './pending';
import * as m from '@hangar/core/src/paraglide/messages';

// `title` só no "Atualizar todas": os avisos vêm agrupados por máquina.
// `incomplete`: o servidor não leu os avisos da versão nova; o aceite vai sem `iniciar`.
type WarningGroup = { server: Server; title?: string; warnings: UpdateWarning[]; incomplete?: boolean };
// `runnable`: quantas máquinas vão rodar; no "Atualizar todas", só as que leram os avisos.
type Loaded = { notes: ClientUpdateNotes | null; version: string; failed: boolean; groups: WarningGroup[]; unreachable: Server[]; runnable: number };

const loadFailed = (request: ConfirmRequest): Loaded =>
  ({ notes: null, version: '', failed: true, groups: [], unreachable: [], runnable: request.machines ? 0 : 1 });

async function load(request: ConfirmRequest): Promise<Loaded> {
  if (!request.machines) {
    const version = await loadVersion(request.server);
    try {
      const raw = await getUpdateNotesEm(request.server);
      const notes = raw ? forClient(raw, 'mobile') : null;
      return { ...version, notes, failed: false, unreachable: [], runnable: 1,
        groups: notes?.warnings.length ? [{ server: request.server, warnings: notes.warnings, incomplete: raw?.incomplete === true }] : [] };
    } catch {
      return { ...loadFailed(request), ...version };
    }
  }
  // No "Atualizar todas" a busca já foi feita no preparo: a versão vem dele, sem outro procurar=1 na ativa.
  let prepared: Awaited<NonNullable<ConfirmRequest['machines']>>;
  try { prepared = await request.machines; } catch { return loadFailed(request); }
  const { run, failed } = prepared;
  // A versão nova é a mesma em todas: as novidades vêm da ativa, ou de outra que respondeu.
  const source = run.find((entry) => entry.server.id === request.server.id && entry.notes) ?? run.find((entry) => entry.notes);
  const version = run.find((entry) => entry.server.id === request.server.id && entry.version)?.version
    ?? run.find((entry) => entry.version)?.version ?? '';
  return { version, notes: source?.notes ? forClient(source.notes, 'mobile') : null, failed: false, unreachable: failed, runnable: run.length,
    groups: run.filter((entry) => entry.notes?.warnings.length).map((entry) => ({
      server: entry.server, title: m.update_all_warnings_from({ server: entry.server.label }), warnings: entry.notes!.warnings,
      incomplete: entry.notes!.incomplete === true })) };
}

async function loadVersion(server: Server): Promise<{ version: string }> {
  // A rota dos avisos não busca no remoto: a consulta com procurar=1 atualiza o alvo antes.
  try {
    const { versao_legivel: v } = await getAtualizacaoEm(server, true);
    return { version: v?.backend && v.remoto ? `${v.backend} → ${v.remoto}` : '' };
  } catch {
    return { version: '' }; // sem a linha da versão; os avisos ainda podem vir
  }
}

export function UpdateConfirmSheet({ request, onClose }: { request: ConfirmRequest | null; onClose: () => void }) {
  const insets = useSafeAreaInsets();
  const c = useSettingsColors();
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [understood, setUnderstood] = useState(false);
  const [modes, setModes] = useState<Record<string, UpdateMode>>({});
  const answered = useRef(false);
  const watch = useScrollWatch();

  useEffect(() => {
    if (!request) return;
    let alive = true;
    void load(request).then((value) => { if (alive) setLoaded(value); }, () => { if (alive) setLoaded(loadFailed(request)); });
    // Fechar pelo gesto ou pelo X é cancelar.
    return () => { alive = false; if (!answered.current) request.resolve(false); };
  }, [request]);

  const close = () => { answered.current = true; request?.resolve(false); onClose(); };
  if (!request) return <ScrollView contentContainerStyle={[styles.sheet, { paddingBottom: insets.bottom + 24 }]}>
    <SheetHeader title={m.mobile_machines_update()} onClose={onClose} />
    <Notice error text={m.update_confirm_gone()} />
  </ScrollView>;

  const notes = loaded?.notes;
  const groups = loaded?.groups ?? [];
  const blocked = !loaded || loaded.runnable === 0 || (groups.length > 0 && !understood);
  const confirm = () => {
    if (blocked) return;
    answered.current = true;
    const accept: UpdateAcceptances = Object.fromEntries(groups.map(({ server, warnings, incomplete }) => [server.id, {
      ids: warnings.map((w) => w.id),
      ...(warnings.some((w) => w.choice === 'mode') ? { mode: modes[server.id] ?? 'package' } : {}),
      ...(incomplete ? { incomplete: true } : {}),
    }]));
    request.resolve(true, accept);
    onClose();
  };
  const all = request.count !== undefined;

  return <ScrollWatch.Provider value={watch.value}>
  <ScrollView contentContainerStyle={[styles.sheet, { paddingBottom: insets.bottom + 24 }]} onScroll={watch.onScroll} scrollEventThrottle={100}>
    <SheetHeader onClose={close} subtitle={loaded?.version || undefined} title={all
      ? m.update_confirm_all_title({ n: String(request.count) })
      : m.mobile_machines_confirm_operation({ action: m.mobile_machines_update(), name: request.server.label })} />
    <Text style={[styles.body, { color: c.muted }]}>{all ? m.update_confirm_all_body() : m.mobile_machines_confirm_operation_body()}</Text>
    {request.checks ? <MachineCheckList checks={request.checks} loaded={loaded} /> : null}
    {!loaded && !request.checks ? <View style={[styles.actions, { alignItems: 'center' }]}>
      <ActivityIndicator color={c.muted} />
      <Text style={[styles.body, { color: c.muted }]}>{m.update_notes_loading()}</Text>
    </View> : null}
    {loaded?.failed ? <Notice error text={m.update_notes_failed()} /> : null}
    {/* Com as linhas, a máquina sem avisos lidos já aparece nelas. */}
    {request.checks ? null : loaded?.unreachable.map((server) => <Notice key={server.id} error text={m.update_all_warnings_failed({ server: server.label })} />)}
    {groups.length ? <Warnings groups={groups} understood={understood} modes={modes}
      onMode={(id, mode) => setModes((v) => ({ ...v, [id]: mode }))}
      onToggle={() => { haptic.selection(); setUnderstood((v) => !v); }} /> : null}
    {notes ? <NewsSections cards={notes.cards} fixes={notes.fixes} /> : null}
    <View style={styles.actions}>
      <Pressable accessibilityRole="button" onPress={close}
        style={({ pressed }) => [styles.button, { borderWidth: 1, borderColor: c.borderStrong }, pressed && { backgroundColor: c.hover }]}>
        <Text style={[styles.buttonLabel, { color: c.text }]}>{m.comum_cancelar()}</Text>
      </Pressable>
      <PrimaryButton label={m.update_confirm_action()} disabled={blocked} onPress={confirm} />
    </View>
  </ScrollView>
  </ScrollWatch.Provider>;
}

/** Uma linha por máquina, preenchida enquanto cada uma responde; a fora do ar já aparece de fora. */
function MachineCheckList({ checks, loaded }: { checks: MachineChecks; loaded: Loaded | null }) {
  const stored = useSyncExternalStore(checks.subscribe, checks.get);
  // A leitura caiu: a linha que ainda procurava não vai mais responder.
  const rows = loaded?.failed ? stored.map((row) => row.check.status === 'consultando'
    ? { ...row, check: { status: 'falhou' as const, error: m.update_notes_failed() } } : row) : stored;
  const online = rows.filter((row) => row.check.status !== 'fora_do_ar');
  const answered = online.filter((row) => row.check.status !== 'consultando').length;
  const finished = !!loaded && answered === online.length;
  // "Pronto" só com versão nova a puxar; em dia só quando todas as do ar estão em dia (uma falha não some no resumo);
  // o resto é que nenhuma pode atualizar. A linha "disponível" só sai depois dos avisos lidos: ela está entre as que rodam.
  const summary = !finished
    ? online.length === 1 ? m.update_all_summary_checking_one() : m.update_all_summary_checking({ n: String(online.length) })
    : loaded.runnable > 0 && rows.some((row) => row.check.status === 'disponivel') ? m.update_all_summary_ready()
    : online.length > 0 && online.every((row) => row.check.status === 'em_dia') ? m.update_all_up_to_date()
    : m.update_all_summary_none();
  return <View>
    <UpdateSummary text={summary} progress={online.length ? answered / online.length : 1} />
    {rows.map(({ server, check }) => <UpdateRow key={server.id} label={server.label} text={checkText(check)} tone={checkTone(check)} />)}
  </View>;
}

/** Bloco âmbar: o "Entendi" mora dentro dele e libera o Atualizar. */
function Warnings({ groups, understood, modes, onMode, onToggle }: { groups: WarningGroup[]; understood: boolean;
  modes: Record<string, UpdateMode>; onMode: (serverId: string, mode: UpdateMode) => void; onToggle: () => void }) {
  const c = useSettingsColors();
  const t = useNewsTones();
  const md = useSmallMarkdown(c.text);
  return <View style={[own.warn, { backgroundColor: t.amberBg, borderColor: t.amberLine }]}>
    {groups.map((g) => <View key={g.server.id} style={own.warnItem}>
      {g.title ? <Text accessibilityRole="header" style={[own.warnTitle, { color: c.text }]}>{g.title}</Text> : null}
      {g.warnings.map((w) => <View key={w.id} style={own.warnItem}>
        <Text accessibilityRole="header" style={[own.warnTitle, { color: t.amber }]}>{`${m.update_notes_important()}: ${w.title}`}</Text>
        <EnrichedMarkdownText markdown={w.text} markdownStyle={md} flavor="github" />
        {w.choice === 'mode' ? <ModeChoice value={modes[g.server.id] ?? 'package'} onChange={(mode) => onMode(g.server.id, mode)}
          label={g.title ? `${g.title}: ${m.update_choice_title()}` : m.update_choice_title()} /> : null}
      </View>)}
    </View>)}
    <Pressable accessibilityRole="checkbox" accessibilityLabel={m.update_notes_understood()} accessibilityState={{ checked: understood }}
      onPress={onToggle} style={own.check}>
      <View style={[own.box, understood ? { backgroundColor: t.violet, borderColor: t.violet } : { borderColor: c.borderStrong }]}>
        {understood ? <Icon name="Check" size={14} color={t.onViolet} /> : null}
      </View>
      <Text style={[own.checkLabel, { color: c.text }]}>{m.update_notes_understood()}</Text>
    </Pressable>
  </View>;
}

/** Como a máquina roda o Hangar, pedido pelo aviso da migração; o pacote é a recomendação. */
function ModeChoice({ value, onChange, label: groupLabel }: { value: UpdateMode; onChange: (mode: UpdateMode) => void; label: string }) {
  const c = useSettingsColors();
  const t = useNewsTones();
  const options = [
    ['package', m.update_choice_package(), m.update_choice_package_desc()],
    ['developer', m.update_choice_developer(), m.update_choice_developer_desc()],
  ] as const;
  return <View accessibilityRole="radiogroup" accessibilityLabel={groupLabel}>
    <Text style={[own.checkLabel, { color: c.text }]}>{m.update_choice_title()}</Text>
    {options.map(([mode, label, desc]) => {
      const on = value === mode;
      return <Pressable key={mode} accessibilityRole="radio" accessibilityLabel={label} accessibilityHint={desc} accessibilityState={{ checked: on }}
        onPress={() => { if (on) return; haptic.selection(); onChange(mode); }} style={own.option}>
        <View style={[own.radio, { borderColor: on ? t.violet : c.borderStrong }]}>
          {on ? <View style={[own.dot, { backgroundColor: t.violet }]} /> : null}
        </View>
        <View style={own.optionText}>
          <Text style={[own.checkLabel, { color: c.text }]}>{label}</Text>
          <Text style={[own.optionDesc, { color: c.muted }]}>{desc}</Text>
        </View>
      </Pressable>;
    })}
  </View>;
}

const own = StyleSheet.create((theme) => ({
  warn: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[3], gap: theme.base.space[2] },
  warnItem: { gap: theme.base.space[1] },
  warnTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  check: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  box: { width: 22, height: 22, borderRadius: theme.base.radius.xs, borderWidth: 1.5, alignItems: 'center', justifyContent: 'center' },
  checkLabel: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  option: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[2] },
  radio: { width: 22, height: 22, borderRadius: theme.base.radius.full, borderWidth: 1.5, alignItems: 'center', justifyContent: 'center' },
  dot: { width: 12, height: 12, borderRadius: theme.base.radius.full },
  optionText: { flex: 1, gap: theme.base.space[0.5] },
  optionDesc: { fontSize: theme.base.text.xs },
}));
