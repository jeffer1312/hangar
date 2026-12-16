import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, AppState, ScrollView, Text, TextInput, View } from 'react-native';
import { Stack, useRouter } from 'expo-router';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  draftReady, errorText, memoryPlaces, memoryTeamOwner, publishedBinding, teamFailure, type MemoryProject, type TeamBinding, type TeamDecision, type TeamDraft, type TeamDraftEntry, type TeamPublished,
  type TeamRegistry, type TeamRequest,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { Sheet } from '../../ui/Sheet';
import { toast } from '../../ui/Toast';
import { Collapse, usePalette } from '../assistant/AssistantPageParts';
import { Pagina } from '../config/Pagina';
import { ChoiceSheet, useSheet } from './MemorySheets';
import { Foot, Group, HoldBar, LinkRow, Pill, Row, Section, StateRow, Tag } from './pageParts';
import { draftSource, noteWhen } from './notesModel';
import { useMemoryServer } from './useMemoryPage';

type Load<T> = { kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; data: T };
type Open = { type: 'draft'; entry: TeamDraftEntry } | { type: 'published'; item: TeamPublished; decision: TeamDecision };

/** Decisões da equipe pela página do dono: os rascunhos de cada projeto e o que já foi publicado. */
export function TeamPage() {
  const router = useRouter();
  const p = usePalette();
  const server = useMemoryServer();
  const team = useMemo(() => (server ? memoryTeamOwner(server) : null), [server]);
  const [drafts, setDrafts] = useState<Load<{ drafts: TeamDraftEntry[]; unreadable: string[] }>>({ kind: 'loading' });
  const [published, setPublished] = useState<Load<TeamPublished[]>>({ kind: 'loading' });
  const [projects, setProjects] = useState<MemoryProject[]>([]);
  const detail = useSheet<Open>();
  const picker = useSheet<true>();
  const seq = useRef(0);

  const load = useCallback(() => {
    if (!team || !server) return;
    const id = ++seq.current;
    const live = () => id === seq.current;
    setDrafts({ kind: 'loading' });
    setPublished({ kind: 'loading' });
    team.drafts().then((data) => { if (live()) setDrafts({ kind: 'ok', data }); }, (e: unknown) => { if (live()) setDrafts({ kind: 'error', text: errorText(e) }); });
    team.published().then((data) => { if (live()) setPublished({ kind: 'ok', data: data.items }); },
      (e: unknown) => { if (live()) setPublished({ kind: 'error', text: errorText(e) }); });
    memoryPlaces(server).then((data) => { if (live()) setProjects(data.projects); }, () => {});
  }, [team, server]);
  useEffect(() => { load(); }, [load]);

  // O conteúdo da equipe não fica na tela com o app em segundo plano: some ao sair e volta relido.
  const closeDetail = detail.gone;
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => {
      if (state === 'active') { load(); return; }
      ++seq.current;
      closeDetail();
      setPublished({ kind: 'loading' });
    });
    return () => sub.remove();
  }, [load, closeDetail]);

  const more = async (item: TeamPublished) => {
    if (!team || item.next_before === null) return;
    try {
      const data = await team.published('', { [item.project]: item.next_before });
      const next = data.items.find((x) => x.project === item.project);
      if (!next) return;
      setPublished((l) => (l.kind === 'ok' ? { kind: 'ok', data: l.data.map((x) => (x.project === item.project
        ? { ...x, decisions: [...x.decisions, ...next.decisions], next_before: next.next_before } : x)) } : l));
    } catch (e) {
      toast.erro(teamFailure(e));
    }
  };
  const access = (project: string, name: string) => router.push({ pathname: '/config/memoria-team-access', params: { project, name } } as never);

  return (
    <Pagina>
      <Stack.Screen options={{ title: '' }} />
      <View style={styles.head}>
        <Text style={[styles.big, { color: p.ink }]} accessibilityRole="header">{m.mobile_memory_team()}</Text>
        <Text style={[styles.lead, { color: p.sub }]}>{m.mobile_memory_team_lead()}</Text>
      </View>
      <Section title={m.mobile_memory_team_drafts_title()}>
        {drafts.kind === 'loading' ? <StateRow text={m.comum_carregando()} /> : null}
        {drafts.kind === 'error' ? <StateRow error text={drafts.text} retryLabel={m.lista_tentar_novamente()} onRetry={load} /> : null}
        {drafts.kind === 'ok' ? drafts.data.drafts.length ? <Group>
          {drafts.data.drafts.map((entry) => <Row key={entry.project} alignTop chevron
            leading={<View style={styles.tagBox}><Tag text={m.mobile_memory_team_draft_tag()} tone="accent" /></View>}
            title={entry.draft.title || m.mobile_memory_team_untitled()} description={`${draftSource(entry.source)} · ${entry.label}`}
            onPress={() => detail.show({ type: 'draft', entry })} />)}
        </Group> : <StateRow text={m.mobile_memory_team_drafts_none()} /> : null}
        {drafts.kind === 'ok' && drafts.data.unreadable.length ? <Foot>{m.mobile_memory_team_unreadable({ n: drafts.data.unreadable.length })}</Foot> : null}
      </Section>
      <Section title={m.mobile_memory_team_published_title()}>
        {published.kind === 'loading' ? <StateRow text={m.comum_carregando()} /> : null}
        {published.kind === 'error' ? <StateRow error text={published.text} retryLabel={m.lista_tentar_novamente()} onRetry={load} /> : null}
        {published.kind === 'ok' && !published.data.length ? <StateRow text={m.mobile_memory_team_published_none()} /> : null}
        {published.kind === 'ok' ? published.data.map((item) => (
          <View key={item.project} style={styles.binding}>
            <Text style={[styles.bindingTitle, { color: p.sub }]}>{m.mobile_memory_team_binding({ team: item.name, org: item.org_name, project: item.label })}</Text>
            {!item.online ? <StateRow text={m.mobile_memory_team_offline()} />
              : !item.decisions.length ? <StateRow text={m.mobile_memory_team_published_none()} />
              : <Group>
                {item.decisions.map((decision) => <Row key={`${decision.id}:${decision.revision}`} alignTop chevron
                  leading={<View style={styles.tagBox}><Tag text={m.mobile_memory_team_published_tag()} tone="ok" /></View>}
                  title={decision.title} description={m.mobile_memory_team_published_by({ author: decision.author, when: noteWhen(decision.updated_at) })}
                  onPress={() => detail.show({ type: 'published', item, decision })} />)}
                {item.next_before !== null ? <LinkRow label={m.mobile_memory_team_more()} onPress={() => void more(item)} /> : null}
              </Group>}
          </View>
        )) : null}
      </Section>
      <Group>
        <Row icon="Users" accent title={m.mobile_memory_team_setup()} description={m.mobile_memory_team_setup_hint()} chevron
          disabled={!projects.length} onPress={() => picker.show(true)} />
      </Group>
      {picker.value ? <ChoiceSheet open={picker.open} onClose={picker.close} onGone={picker.gone} title={m.mobile_memory_team_setup()}
        options={projects.map((x) => ({ id: x.id, title: x.label, subtitle: x.path, selected: false }))}
        onPick={(id) => access(id, projects.find((x) => x.id === id)?.label ?? '')} /> : null}
      {detail.value && team ? <Sheet open={detail.open} onDismiss={detail.gone} sizes={['large']} scrollable>
        <TeamDetail open={detail.value} run={team.run} onAccess={access}
          onDone={(text) => { toast.ok(text); detail.close(); load(); }} />
      </Sheet> : null}
    </Pagina>
  );
}

type Run = ReturnType<typeof memoryTeamOwner>['run'];

/** Um rascunho ou uma decisão publicada: texto, quem vai ver, publicar com confirmação, descartar ou retirar segurando. */
function TeamDetail({ open, run, onAccess, onDone }: {
  open: Open; run: Run; onAccess: (project: string, name: string) => void; onDone: (text: string) => void;
}) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const project = open.type === 'draft' ? open.entry.project : open.item.project;
  const label = open.type === 'draft' ? open.entry.label : open.item.label;
  const draftBinding = open.type === 'draft' ? open.entry.binding : null;
  const item = open.type === 'published' ? open.item : null;
  // A decisão publicada não traz o cartão do vínculo: retirar usa o que a consulta de status devolve.
  const [card, setCard] = useState<TeamBinding | null>(null);
  const binding = draftBinding ?? card;
  const [registry, setRegistry] = useState<Load<TeamRegistry | null>>({ kind: 'loading' });
  const [draft, setDraft] = useState<TeamDraft | null>(open.type === 'draft' ? open.entry.draft : null);
  const [editing, setEditing] = useState(false);
  const [preview, setPreview] = useState<{ draft: TeamDraft; token: string } | null>(null);
  const [busy, setBusy] = useState(false);

  const send = useCallback(async (request: TeamRequest) => run(project, request, binding), [run, project, binding]);
  useEffect(() => {
    // Quem vai ver: o registro do vínculo do projeto, lido na hora.
    run(project, { op: 'status' }, draftBinding).then((s) => {
      setRegistry({ kind: 'ok', data: s.registry });
      if (item) setCard(publishedBinding(item, s));
    }, (e: unknown) => setRegistry({ kind: 'error', text: teamFailure(e) }));
  }, [run, project, draftBinding, item]);

  const act = async (request: TeamRequest, ok: string) => {
    setBusy(true);
    try {
      const status = await send(request);
      if (request.op === 'preview') {
        const next = status.registry?.preview;
        if (next) { setPreview(next); setRegistry({ kind: 'ok', data: status.registry }); } else toast.erro(m.memory_team_failure());
        return;
      }
      onDone(ok);
    } catch (e) {
      toast.erro(teamFailure(e));
    } finally {
      setBusy(false);
    }
  };
  const confirmHold = (title: string, action: string, run: () => void) => Alert.alert(title, '', [
    { text: m.comum_cancelar(), style: 'cancel' }, { text: action, style: 'destructive', onPress: run },
  ]);

  const reg = registry.kind === 'ok' ? registry.data : null;
  const audience = registry.kind === 'loading' ? m.comum_carregando() : registry.kind === 'error' ? registry.text
    : reg ? m.mobile_memory_team_audience({ team: reg.name, n: reg.audience.length }) : m.mobile_memory_team_unbound();
  const content = open.type === 'draft' ? draft : open.decision;
  const md = mkMarkdownStyle(theme);
  const discard = () => void act({ op: 'draft', draft: null }, m.mobile_memory_team_discarded());
  const withdraw = () => open.type === 'published'
    && void act({ op: 'withdraw', id: open.decision.id, expected_revision: open.decision.revision }, m.memory_team_withdrawn());

  return (
    <ScrollView contentContainerStyle={styles.sheet} nestedScrollEnabled keyboardShouldPersistTaps="handled">
      <View style={styles.tags}>
        {open.type === 'draft' ? <Tag text={m.mobile_memory_team_draft_private()} tone="accent" /> : <Tag text={m.mobile_memory_team_published_tag()} tone="ok" />}
      </View>
      {editing && draft ? <DraftFields draft={draft} onChange={setDraft} /> : content ? <>
        <Text selectable style={[styles.h2, { color: p.ink }]} accessibilityRole="header">{content.title || m.mobile_memory_team_untitled()}</Text>
        {content.body ? <EnrichedMarkdownText markdown={content.body} markdownStyle={md} flavor="github" /> : null}
        {content.rationale ? <View style={styles.block}>
          <Text style={[styles.label, { color: p.sub }]}>{m.memory_team_rationale()}</Text>
          <EnrichedMarkdownText markdown={content.rationale} markdownStyle={md} flavor="github" />
        </View> : null}
        {content.applies_to ? <View style={styles.block}>
          <Text style={[styles.label, { color: p.sub }]}>{m.memory_team_applies()}</Text>
          <Text selectable style={[styles.text, { color: p.ink }]}>{content.applies_to}</Text>
        </View> : null}
      </> : null}
      <Group>
        <Row title={m.mobile_memory_from()} description={open.type === 'draft' ? `${draftSource(open.entry.source)} · ${label}`
          : m.mobile_memory_team_published_by({ author: open.decision.author, when: noteWhen(open.decision.updated_at) })} />
        <Row title={m.mobile_memory_team_who()} description={audience} chevron onPress={() => onAccess(project, label)} />
      </Group>
      {open.type === 'draft' && draft ? <>
        {editing ? <View style={styles.buttons}>
          <Pill label={m.comum_cancelar()} onPress={() => { setDraft(open.entry.draft); setEditing(false); }} />
          <Pill label={m.mobile_memory_save()} primary disabled={busy}
            onPress={() => void act({ op: 'draft', draft }, m.memory_team_saved())} />
        </View> : <View style={styles.buttons}>
          <Pill label={m.mobile_memory_team_edit()} onPress={() => setEditing(true)} disabled={busy} />
          <Pill label={m.mobile_memory_team_review()} primary disabled={busy || !reg || reg.role === 'reader' || !draftReady(draft)}
            onPress={() => void act({ op: 'preview', draft }, '')} />
        </View>}
        {!draftReady(draft) ? <Foot>{m.memory_team_required()}</Foot> : null}
        <Collapse open={!!preview}>
          <View style={[styles.confirm, { backgroundColor: p.s1, borderColor: p.line }]}>
            <Text style={[styles.confirmTitle, { color: p.ink }]}>{m.mobile_memory_team_publish_title({ team: reg?.name ?? '' })}</Text>
            <Text style={[styles.text, { color: p.sub }]}>{m.mobile_memory_team_publish_body({ n: reg?.audience.length ?? 0 })}</Text>
            <View style={styles.buttons}>
              <Pill label={m.comum_cancelar()} onPress={() => setPreview(null)} />
              <Pill label={m.mobile_memory_team_publish()} primary disabled={busy || !preview || !reg?.audience.length}
                onPress={() => { if (preview) void act({ op: 'publish', draft: preview.draft, token: preview.token }, m.memory_team_published()); }} />
            </View>
          </View>
        </Collapse>
        <HoldBar label={m.mobile_memory_team_hold_discard()} disabled={busy} onDone={discard}
          onConfirm={() => confirmHold(m.mobile_memory_team_discard_title(), m.mobile_memory_team_discard(), discard)} />
      </> : null}
      {open.type === 'published' && open.decision.can_revise ? <HoldBar label={m.mobile_memory_team_hold_withdraw()} disabled={busy || !binding}
        onDone={withdraw} onConfirm={() => confirmHold(m.mobile_memory_team_withdraw_title(), m.mobile_memory_team_withdraw(), withdraw)} /> : null}
      <Foot>{m.mobile_memory_team_lead()}</Foot>
    </ScrollView>
  );
}

/** Os quatro campos do rascunho, como o servidor guarda. */
function DraftFields({ draft, onChange }: { draft: TeamDraft; onChange: (next: TeamDraft) => void }) {
  const p = usePalette();
  const field = (key: 'title' | 'body' | 'rationale' | 'applies_to', label: string, multiline: boolean) => (
    <View style={styles.block} key={key}>
      <Text style={[styles.label, { color: p.sub }]}>{label}</Text>
      <TextInput value={draft[key]} onChangeText={(text) => onChange({ ...draft, [key]: text })} multiline={multiline} accessibilityLabel={label}
        textAlignVertical="top" style={[styles.field, multiline && styles.area, { backgroundColor: p.s2, color: p.ink }]} />
    </View>
  );
  return <>
    <Text style={[styles.text, { color: p.ter }]}>{m.memory_team_policy()}</Text>
    {field('title', m.memory_team_subject(), false)}
    {field('body', m.memory_team_body(), true)}
    {field('rationale', m.memory_team_rationale(), true)}
    {field('applies_to', m.memory_team_applies(), true)}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  head: { gap: theme.base.space[1], marginHorizontal: theme.base.space[1.5] },
  big: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, letterSpacing: -0.5 },
  lead: { fontSize: theme.base.text.xs, lineHeight: 18 },
  tagBox: { marginTop: theme.base.space[0.5] },
  binding: { gap: theme.base.space[1.5], marginBottom: theme.base.space[3] },
  bindingTitle: { fontSize: theme.base.text.xxs, marginHorizontal: theme.base.space[1] },
  sheet: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[10], gap: theme.base.space[3] },
  tags: { flexDirection: 'row', gap: theme.base.space[1.5] },
  h2: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, lineHeight: 28 },
  block: { gap: theme.base.space[1] },
  label: { fontSize: theme.base.text.xs },
  text: { fontSize: theme.base.text.xs, lineHeight: 18 },
  buttons: { flexDirection: 'row', gap: theme.base.space[2] },
  confirm: { borderRadius: theme.base.radius.md, borderWidth: 1, padding: theme.base.space[3], gap: theme.base.space[2], marginTop: theme.base.space[1] },
  confirmTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  field: { minHeight: 44, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.sm },
  area: { minHeight: 96, paddingTop: theme.base.space[3] },
}));
