import { useCallback, useEffect, useMemo, useRef, useState, type Ref } from 'react';
import { Pressable, Text, View, type ScrollView, type ScrollViewProps } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { KeyboardAvoidingView, KeyboardAwareScrollView, type KeyboardAwareScrollViewRef } from 'react-native-keyboard-controller';
import { useIsFocused, useRouter } from 'expo-router';
import {
  BENCH_REQUEST_MAX_FILES, BENCH_REQUEST_MAX_TEXT, agentFailure, basename, benchRequestFailure, errorText, makeBenchVariant, requestAgents, requestBlock, requestLine,
  startBenchRequest, uploadAssistantFile, type BenchAgentEntry, type BenchOverview, type BenchRequestSummary, type BenchRunSummary, type BenchVariant, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ComposerActions, ComposerBox, ComposerDock, ComposerInput } from '../../chat/ComposerField';
import { VoiceAttachments } from '../../chat/VoiceAttachments';
import { diskFileSize, sendFromDisk } from '../../net/uploadFromDisk';
import { AttachSheet } from '../../ui/AttachSheet';
import type { PickedAttachment } from '../../ui/attachmentPicker';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { ensureAiConsent, hasAiConsent } from '../aiConsent/aiConsent';
import { AttachmentStrip, createAttachmentSlot, dropCopy, updateSlot, useComposerAttachments, type AttachmentSlot } from '../attachments/composerAttachments';
import { useSettingsColors } from '../config/colors';
import { Pagina } from '../config/Pagina';
import { keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import { Segmented } from '../config/Segmented';
import { Button } from '../config/WhatsAppParts';
import { CwdPicker } from '../create/CwdPicker';
import { useHomeDictation } from '../create/useHomeDictation';
import { DictationStyleMenu, useDictationStyleLabel } from '../ditado/EstiloPill';
import { dropDictation } from '../ditado/dictationAudio';
import { voiceRequest } from '../../stores/voiceRequest';
import { TourAnchor } from '../tour/TourAnchor';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { ReportSheet, SheetTitle } from '../usage/CostsVisuals';
import { DuelRow, GroupTitle } from './BenchParts';
import { Notice, Status, useBenchAction, useOverview } from './benchLoad';
import { DuelRanking } from './DuelRanking';
import { RequestAgents } from './RequestAgents';
import { useRequestDraft, type RequestDraft } from './requestDraft';

type Tab = 'ask' | 'list' | 'ranking';
type Open = (params: Record<string, string>) => void;

// Os botões do compositor ficam abaixo do cursor e também precisam escapar do teclado.
const BELOW_CURSOR = 96;
const ComposerScroll = ({ ref, ...props }: ScrollViewProps & { ref?: Ref<ScrollView> }) =>
  <KeyboardAwareScrollView {...props} ref={ref as Ref<KeyboardAwareScrollViewRef>} bottomOffset={BELOW_CURSOR} disableScrollOnKeyboardHide />;

/** A aba Duelo: fazer um pedido, os duelos da lista pronta e o ranking. */
export function RequestHome({ server }: { server: Server }) {
  const router = useRouter();
  const [tab, setTab] = useState<Tab>('ask');
  const { overview, reload, data, active } = useOverview(server, { progress: true });
  const open: Open = (params) => router.push({ pathname: '/config/bench', params: { server: server.id, ...params } } as never);
  return <Pagina Scroll={ComposerScroll}>
    <Segmented<Tab> label={m.bench_request_tabs()} value={tab} onChange={setTab} minHeight={44} options={[
      { v: 'ask', label: m.native_bench_request_tab_ask() }, { v: 'list', label: m.native_bench_request_tab_list() }, { v: 'ranking', label: m.native_bench_duel_ranking() },
    ]} />
    {tab === 'ranking' ? <DuelRanking server={server} /> : <Status load={overview} retry={reload}>{(now) => (tab === 'ask'
      ? now.requests ? <Ask server={server} overview={now} requests={now.requests} active={active} open={open} /> : <Notice text={m.native_bench_request_old_server()} />
      : now.duels ? <>
        {now.duels.length ? <MachineGroup>{now.duels.map((d) => <DuelRow key={d.run_id} duel={d} stopped={data?.interrupted?.run_id === d.run_id ? data.interrupted : undefined}
          onPress={() => open({ view: 'duel', run: d.run_id })} />)}</MachineGroup> : null}
        <MachineHelp>{m.bench_mobile_duel_desktop_only()}</MachineHelp>
      </> : <Notice text={m.bench_mobile_duel_old_server()} />)}</Status>}
  </Pagina>;
}

function Ask({ server, overview, requests, active, open }: {
  server: Server; overview: BenchOverview; requests: BenchRequestSummary[]; active: BenchRunSummary | null; open: Open;
}) {
  const c = useSettingsColors();
  return <>
    <View style={styles.hero}>
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.native_bench_request_title()}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{m.native_bench_request_intro()}</Text>
    </View>
    <Draft server={server} overview={overview} active={active} open={open} />
    {requests.length ? <>
      <GroupTitle>{m.native_bench_request_previous()}</GroupTitle>
      <MachineGroup>{requests.map((x) => <PreviousRow key={x.run_id} request={x} onPress={() => open({ view: 'request', run: x.run_id })} />)}</MachineGroup>
    </> : null}
  </>;
}

/** Quem lê o rascunho é só esta parte: cada tecla o muda, e a lista de pedidos não redesenha junto. */
function Draft({ server, overview, active, open }: { server: Server; overview: BenchOverview; active: BenchRunSummary | null; open: Open }) {
  const state = useRequestDraft(server);
  return <Status load={state.load} retry={state.retry}>{() => (state.draft?.request_id ? <Compose server={server} overview={overview} active={active} state={state} open={open} />
    : <Notice text={m.native_bench_request_old_server()} />)}</Status>;
}

/** O pedido e, à direita, só o logo de quem ganhou ou em que pé ele está. */
function PreviousRow({ request, onPress }: { request: BenchRequestSummary; onPress: () => void }) {
  const c = useSettingsColors();
  const title = request.title || m.native_bench_request_untitled();
  const line = requestLine(request);
  const won = request.picked?.choice === 'answer' ? request.picked.harness : null;
  return <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={`${title}, ${line}`}
    style={({ pressed }) => [styles.previous, { borderTopColor: c.border }, pressed && { backgroundColor: c.hover }]}>
    <Text numberOfLines={1} style={[styles.previousTitle, { color: c.text }]}>{title}</Text>
    {won ? <ProviderGlyph provider={won} size={22} /> : <Text style={[styles.small, { color: request.stage === 'choosing' ? c.accentText : c.muted }]}>{line}</Text>}
  </Pressable>;
}

// Os anexos que ainda sobem, por máquina: sair e voltar no meio não os perde.
const slots = new Map<string, AttachmentSlot>();
const uploading = new Set<string>();
const NONE_FAILED: Record<string, string> = {};
function slotOf(server: Server): AttachmentSlot {
  const key = serverScope(server);
  let slot = slots.get(key);
  if (!slot) { slot = createAttachmentSlot(); slots.set(key, slot); }
  return slot;
}
function release(slot: AttachmentSlot, uri: string) {
  dropCopy(uri);
  updateSlot(slot, { attachments: slot.attachments.filter((a) => a.uri !== uri) });
}

const uploadFile = async (server: Server, a: PickedAttachment) => {
  const size = a.size ?? await diskFileSize(a.uri);
  return (await uploadAssistantFile(server, { name: a.name, type: a.mime, size }, undefined, sendFromDisk(a.uri))).file;
};

/** Sobe cada anexo na hora em que ele é escolhido; o que já subiu passa para o rascunho. */
function useRequestFiles(server: Server, state: RequestDraft, voices: number) {
  const slot = slotOf(server);
  const files = state.draft?.request.files ?? [];
  const field = useComposerAttachments(slot, {
    limit: { max: BENCH_REQUEST_MAX_FILES - files.length - voices, error: () => m.assistant_attachments_max({ max: BENCH_REQUEST_MAX_FILES }) },
  });
  // Fora da tela, como o anexo: o envio que começou numa visita pode falhar na seguinte.
  const failedKey = useKeptPage('bench', serverScope(server))('request-upload-failed');
  const [failed] = useKept<Record<string, string>>(failedKey, NONE_FAILED);
  const { attachments } = field;
  const { edit } = state;
  const forget = useCallback((uri: string) => keptSet<Record<string, string>>(failedKey, ({ [uri]: _gone, ...rest }) => rest, NONE_FAILED), [failedKey]);
  const upload = useCallback(async (a: PickedAttachment) => {
    if (uploading.has(a.uri)) return;
    uploading.add(a.uri);
    try {
      const file = await uploadFile(server, a);
      // Tirado enquanto subia: não volta.
      if (!slot.attachments.some((x) => x.uri === a.uri)) return;
      edit((draft) => ({ ...draft, files: [...draft.files, { file, name: a.name }] }));
      release(slot, a.uri);
    } catch (e) {
      keptSet<Record<string, string>>(failedKey, (prev) => ({ ...prev, [a.uri]: errorText(e) }), NONE_FAILED);
    } finally {
      uploading.delete(a.uri);
    }
  }, [server, slot, edit, failedKey]);
  useEffect(() => { for (const a of attachments) if (!(a.uri in failed)) void upload(a); }, [attachments, failed, upload]);
  return { ...field, files, failed, retry: forget, remove: (uri: string) => { forget(uri); release(slot, uri); } };
}

function useRequestAgents(server: Server, state: RequestDraft, overview: BenchOverview) {
  const { draft, roster } = state;
  const last = overview.runs[0];
  const ids = useMemo(() => (draft ? requestAgents(draft, roster, last?.competitors.map((x) => x.id)) : []), [draft, roster, last]);
  const agents = ids.flatMap((id) => roster.find((x) => x.id === id) ?? []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const swap = async (old: BenchAgentEntry | null, variant: BenchVariant): Promise<boolean> => {
    if (busy) return false;
    setBusy(true);
    setError(null);
    try {
      // O servidor apaga o agente criado que nenhum rascunho cita: os de agora vão gravados antes do pedido e o novo logo depois.
      state.edit((d) => ({ ...d, competitors: ids }));
      await state.flush();
      const made = await makeBenchVariant(server, variant, old);
      if (made.id === old?.id) return true;
      if (ids.includes(made.id)) { setError(m.native_bench_request_agent_repeated()); haptic.error(); return false; }
      state.learn(made);
      state.edit((d) => ({ ...d, competitors: old ? d.competitors.map((id) => (id === old.id ? made.id : id)) : [...d.competitors, made.id] }));
      await state.flush();
      return true;
    } catch (e) {
      setError(agentFailure(e));
      haptic.error();
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { ids, agents, busy, error, clear: () => setError(null), swap, remove: (id: string) => state.edit((d) => ({ ...d, competitors: ids.filter((x) => x !== id) })) };
}

function Compose({ server, overview, active, state, open }: {
  server: Server; overview: BenchOverview; active: BenchRunSummary | null; state: RequestDraft; open: Open;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { edit, flush } = state;
  const { text, project } = state.draft!.request;
  const setText = (next: (now: string) => string) => edit((draft) => ({ ...draft, text: next(draft.text) }));
  const who = useRequestAgents(server, state, overview);
  const dictation = useHomeDictation(server, (spoken) => {
    let typed = '';
    if (setText((now) => { typed = now; return now.trim() ? `${now.trimEnd()} ${spoken}` : spoken; })) return;
    // Sem ir ao disco, quem fica é o áudio: os dois juntos dobrariam a fala.
    setText(() => typed);
    return false;
  }, { screen: 'bench', deliverAfterUnmount: true });
  const files = useRequestFiles(server, state, dictation.attachments.length);
  const [attachOpen, setAttachOpen] = useState(false);
  const [styleOpen, setStyleOpen] = useState(false);
  const [projectOpen, setProjectOpen] = useState(false);
  const [focused, setFocused] = useState(false);
  const styleLabel = useDictationStyleLabel(server);
  // Sair da tela com o microfone aberto para e transcreve, como na conversa.
  const screenFocused = useIsFocused();
  const here = useRef(screenFocused);
  here.current = screenFocused;
  useEffect(() => () => { here.current = false; }, []);
  const { gravando: recording, transcribing, stop } = dictation;
  useEffect(() => { if (!screenFocused && recording) void stop(); }, [screenFocused, recording, stop]);

  const [sent, act] = useBenchAction<'send'>(server, 'request-send', () => {}, { failure: (e) => benchRequestFailure(e).text, reloadOn: 'error' });
  const sending = sent.busy !== null;
  // A fala que não virou texto vai como arquivo do pedido, com a frase que diz o que fazer com ele.
  // O pedido cita cada um pelo nome, e o gravador dá o mesmo nome a todos. Para o servidor, maiúscula não distingue nome.
  const taken = new Set(files.files.map((f) => f.name.toLowerCase()));
  const audios = dictation.attachments.map((a) => {
    let name = a.name;
    for (let n = 2; taken.has(name.toLowerCase()); n++) name = a.name.replace(/(\.[^.]*)?$/, (extension) => `-${n}${extension}`);
    taken.add(name.toLowerCase());
    return { ...a, name };
  });
  const crowded = files.files.length + files.attachments.length + audios.length > BENCH_REQUEST_MAX_FILES;
  const withVoice = (typed: string) => [typed.trim(), ...audios.map((a) => `${a.name}: ${voiceRequest(a.durationMs)}`)].filter(Boolean).join('\n\n');
  const block = requestBlock(withVoice(text), who.ids);
  const rising = files.attachments.filter((a) => !(a.uri in files.failed));
  const ready = !block && !crowded && !active && !sending && !who.busy && !recording && !transcribing && !files.copying && !files.attachments.length;
  // Sem resposta, o pedido pode ter começado, e o mesmo id devolve aquele: só o áudio que foi na primeira vez está nele.
  const unanswered = useRef<{ id: string; voices: string[] } | null>(null);
  const send = async () => {
    if (!ready || (!hasAiConsent() && !(await ensureAiConsent()))) return;
    await act('send', async () => {
      const voices = await Promise.all(audios.map(async (a) => ({ file: await uploadFile(server, a), name: a.name })));
      edit((draft) => ({ ...draft, competitors: who.ids }));
      const saved = await flush();
      const id = saved.request_id!;
      if (unanswered.current?.id !== id) unanswered.current = { id, voices: audios.map((a) => a.voiceId!) };
      const delivered = unanswered.current.voices;
      const run = await startBenchRequest(server, id, { ...saved.request, text: withVoice(saved.request.text), files: [...saved.request.files, ...voices] })
        .catch((e: unknown) => { if ((e as { status?: number } | null)?.status) unanswered.current = null; throw e; });
      for (const { voiceId } of audios) if (delivered.includes(voiceId!)) dropDictation(voiceId!);
      // Os agentes e o projeto ficam para o próximo pedido.
      edit((draft) => ({ ...draft, text: '', files: [] }));
      if (here.current) open({ view: 'request', run });
    });
  };
  const note = crowded ? m.assistant_attachments_max({ max: BENCH_REQUEST_MAX_FILES }) : block === 'long' ? m.native_bench_duel_own_long({ max: String(BENCH_REQUEST_MAX_TEXT) }) : active && !sending ? m.native_bench_new_one_at_a_time()
    : block === 'agents' ? m.native_bench_request_pick_agents() : m.native_bench_request_goes_to({ count: String(who.ids.length) });
  return <>
    <RequestAgents server={server} agents={who.agents} busy={who.busy || sending} error={who.error} onOpen={who.clear} onSwap={who.swap} onRemove={who.remove} />
    <TourAnchor id="bench-request"><ComposerDock>
      <ComposerBox focused={focused || recording} recording={recording} lastMinute={dictation.limit?.lastMinute}
        field={<ComposerInput value={text} onChangeText={(next) => setText(() => next)} placeholder={m.native_bench_request_placeholder()} accessibilityLabel={m.native_bench_request_placeholder()}
          editable={!sending} onFocus={() => setFocused(true)} onBlur={() => setFocused(false)} recording={recording} rms={dictation.rms} limit={dictation.limit} onCancelRecording={dictation.cancel}
          onPaste={(picked, error) => { if (!sending && !recording) files.paste(picked, error); }} />}
        below={dictation.busyText || dictation.voices.length || dictation.undo || dictation.error ? <>
          <VoiceAttachments voices={dictation.voices} busy={dictation.busyText} label={dictation.silent ? m.composer_transcricao_vazia() : m.dictation_goes_as_audio()}
            disabled={sending || recording}
            onRetry={dictation.retry} onRemove={dictation.discardPending} onUndo={dictation.undo} />
          {dictation.error ? <Notice text={dictation.error} error /> : null}
        </> : null}
        footer={<ComposerActions attach={{ onPress: () => setAttachOpen(true), disabled: sending || recording }}
          mic={{ onPress: () => void dictation.toggle(), disabled: sending || transcribing, busy: transcribing, showBusy: true, recording, styleLabel, onStyle: () => setStyleOpen(true) }}
          afterMic={<Pressable onPress={() => setProjectOpen(true)} disabled={sending || recording} hitSlop={5} accessibilityRole="button"
            accessibilityLabel={project ? m.native_bench_request_project({ name: basename(project) }) : m.native_bench_request_no_project()} accessibilityState={{ disabled: sending || recording }}
            style={({ pressed }) => [styles.project, pressed && { backgroundColor: c.hover }, (sending || recording) && styles.off]}>
            <Icon name="Folder" size={16} color={c.muted} />
            <Text numberOfLines={1} style={[styles.projectName, { color: c.muted }]}>{project ? basename(project) : m.native_bench_request_no_project()}</Text>
            <Icon name="ChevronDown" size={13} color={c.faint} />
          </Pressable>}
          settings={null}
          send={recording ? { label: m.native_bench_request_voice_done(), editing: true, disabled: false, onPress: () => void dictation.toggle() }
            : { label: m.native_bench_request_send(), disabled: !ready, busy: sending || rising.length > 0 || files.copying > 0, showBusy: true, onPress: () => void send() }} />}>
        {files.files.length ? <View style={styles.files}>{files.files.map((f) => <View key={f.file} style={[styles.file, { backgroundColor: c.inset, borderColor: c.border }]}>
          <Text numberOfLines={1} style={[styles.small, styles.shrink, { color: c.text }]}>{f.name}</Text>
          <Pressable onPress={() => edit((draft) => ({ ...draft, files: draft.files.filter((x) => x.file !== f.file) }))} disabled={sending} hitSlop={15}
            accessibilityRole="button" accessibilityLabel={m.bench_request_remove_file({ name: f.name })}><Icon name="X" size={14} color={c.muted} /></Pressable>
        </View>)}</View> : null}
        <AttachmentStrip attachments={files.attachments} onRemove={files.remove} disabled={sending} />
      </ComposerBox>
    </ComposerDock></TourAnchor>
    <Text style={[styles.small, styles.under, { color: crowded || block === 'long' ? theme.tokens.status.error : c.faint }]} accessibilityLiveRegion="polite">
      {rising.length || files.copying ? m.native_bench_request_sending_files() : note}</Text>
    {sent.error ? <Notice text={sent.error} error /> : null}
    {files.error ? <Notice text={files.error} error /> : null}
    {files.attachments.map((a) => (files.failed[a.uri] ? <Failure key={a.uri} text={m.native_bench_request_upload_failed({ name: a.name, error: files.failed[a.uri] })}
      label={m.bench_mobile_retry()} onRetry={() => files.retry(a.uri)} /> : null))}
    {state.error ? <Failure text={m.bench_request_draft_failed({ error: state.error })} label={m.bench_mobile_retry()} onRetry={() => void flush().catch(() => {})} /> : null}
    <DictationStyleMenu open={styleOpen} onClose={() => setStyleOpen(false)} server={server} />
    <AttachSheet open={attachOpen} onClose={() => setAttachOpen(false)} onPick={files.pick} onError={files.setError}
      onPaste={() => files.pasteClipboard((pasted) => setText((now) => now + pasted))} dictationStyle={{ label: styleLabel, onPress: () => setStyleOpen(true) }} />
    <ReportSheet open={projectOpen} onDismiss={() => setProjectOpen(false)} sizes={['large']} scrollable>
      {projectOpen ? <ProjectSheet server={server} project={project} onPick={(path) => edit((draft) => ({ ...draft, project: path }))} onClose={() => setProjectOpen(false)} /> : null}
    </ReportSheet>
  </>;
}

function Failure({ text, label, onRetry }: { text: string; label: string; onRetry: () => void }) {
  return <View style={styles.failure}>
    <Notice text={text} error />
    <Button kind="ghost" label={label} onPress={onRetry} />
  </View>;
}

function ProjectSheet({ server, project, onPick, onClose }: { server: Server; project: string | null; onPick: (path: string | null) => void; onClose: () => void }) {
  return <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.sheet}>
    <SheetTitle>{project ? m.native_bench_request_project({ name: basename(project) }) : m.native_bench_request_no_project()}</SheetTitle>
    <MachineHelp>{m.native_bench_request_project_hint()}</MachineHelp>
    <MachineGroup><MachineRow title={m.native_bench_request_no_project()} selected={!project} action={!!project} onPress={() => { onPick(null); onClose(); }} /></MachineGroup>
    <CwdPicker server={server} selected={project} autoSelect={false} onPick={onPick} onDone={onClose} />
  </KeyboardAvoidingView>;
}

const styles = StyleSheet.create((theme) => ({
  hero: { paddingTop: theme.base.space[4], paddingHorizontal: theme.base.space[1], gap: theme.base.space[1.5] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  shrink: { flexShrink: 1 },
  under: { paddingHorizontal: theme.base.space[4] },
  project: { flexShrink: 1, minHeight: 34, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.full },
  projectName: { flexShrink: 1, fontSize: theme.base.text.sm },
  off: { opacity: 0.5 },
  files: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1.5] },
  file: { maxWidth: '100%', minHeight: 32, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2], borderWidth: 1,
    borderRadius: theme.base.radius.md },
  failure: { gap: theme.base.space[2] },
  previous: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], borderTopWidth: 1 },
  previousTitle: { flex: 1, minWidth: 0, fontSize: theme.base.text.sm },
  sheet: { flex: 1, minHeight: 480, paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[6], gap: theme.base.space[3] },
}));
