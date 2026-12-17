import { useMemo, type ReactNode } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  agentReport, editCounts, extractEditPaths, extractEdits, extractFilePath, fileName, firstSentence, formatElapsed, hangarToolName, jsonEntries,
  lastUsefulLine, memoryToolView, nomeFerramenta, parseToolJson, pathParts, plainMarkdown, questionAnswers, summarizeToolInput, summarizeToolResult,
  toolResultText, toolSheetKind, webLinks, withoutExitLine, type ChatEvent, type MemoryNote, type MemorySheetNote, type ToolPhase, type ToolSheetKind,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { kindTag, noteWhen } from '../../features/privateMemory/notesModel';
import { Icon } from '../../ui/Icon';
import { openTextLink } from '../openTextLink';
import { exitCode } from './desktopLook';
import { EditDiff } from './EditDiff';
import {
  Caption, Card, CardTop, Collapsible, JsonView, LinkRow, Mono, OutputBlock, PathLine, Prose, SectionLabel, Signature, Summary, Title, type TagTone,
} from './ToolSheetParts';

export interface SheetInput {
  use: ChatEvent;
  result: ChatEvent | null;
  phase: ToolPhase;
  cwd?: string;
  /** Saída do comando que ainda roda, lida ao vivo, e o erro dessa leitura. */
  live: { text: string | null; error: string | null };
  full: boolean;
  onFull: () => void;
  onOpenNote?: (note: { id: string; layer: string }) => void;
}

/** O que a barra de baixo e o rótulo de cima precisam saber de uma chamada. */
export interface SheetModel {
  kind: ToolSheetKind;
  label: string;
  detail: string;
  copyText: string;
  /** Nota que "Abrir na Memória" abre. */
  note: { id: string; layer: string } | null;
  /** Saída longa o bastante para "Saída inteira". */
  longOutput: boolean;
}

const str = (v: unknown) => (typeof v === 'string' ? v : '');
const OUTPUT_MAX = 20;

export function layerName(layer: string): string {
  if (layer === 'pessoal') return m.memory_page_place_personal();
  if (layer === 'conhecimento') return m.memory_page_place_knowledge();
  return m.mobile_tool_sheet_layer_project();
}

function elapsed(use: ChatEvent, result: ChatEvent | null): string {
  return typeof use.ts === 'number' && typeof result?.ts === 'number' && result.ts >= use.ts ? formatElapsed(result.ts - use.ts) : '';
}

function phaseWord(phase: ToolPhase): string {
  return phase === 'pending' ? m.mobile_tool_sheet_running() : phase === 'error' ? m.mobile_tool_sheet_failed() : m.mobile_tool_sheet_done();
}

function kindLabel(kind: ToolSheetKind, name: string | null | undefined): string {
  switch (kind) {
    case 'memory': return m.mobile_tool_sheet_kind_memory();
    case 'command': return m.mobile_tool_sheet_kind_command();
    case 'script': return m.mobile_tool_sheet_kind_script();
    case 'edit': return m.mobile_tool_sheet_kind_edit();
    case 'read': return m.mobile_tool_sheet_kind_read();
    case 'agent': return m.mobile_tool_sheet_kind_agent();
    case 'web': return m.mobile_tool_sheet_kind_web();
    case 'question': return m.mobile_tool_sheet_kind_question();
    default: return hangarToolName(name) ? m.mobile_tool_sheet_kind_hangar() : m.mobile_tool_sheet_kind_tool();
  }
}

const notesCount = (n: number) => (n === 1 ? m.mobile_tool_sheet_found_1() : m.mobile_tool_sheet_found({ n }));
const sourcesCount = (n: number) => (n === 1 ? m.mobile_tool_sheet_sources_1() : m.mobile_tool_sheet_sources({ n }));

export function sheetModel(use: ChatEvent, result: ChatEvent | null, phase: ToolPhase): SheetModel {
  const name = use.tool_name;
  const input = use.tool_input ?? {};
  const raw = result?.result ?? '';
  const text = toolResultText(raw);
  let kind = toolSheetKind(name);
  const base = { label: kindLabel(kind, name), detail: elapsed(use, result) || phaseWord(phase), copyText: text, note: null, longOutput: false };
  if (kind === 'memory') {
    const view = memoryToolView(name, input, raw);
    if (!view) return { ...base, kind: 'other', label: kindLabel('memory', name) };
    if (view.verb === 'forget') return { ...base, kind, detail: m.mobile_tool_sheet_forgot(), copyText: view.id };
    if (view.verb === 'search') return { ...base, kind, detail: notesCount(view.notes.length), copyText: view.notes.map((n) => n.title).join('\n') };
    return { ...base, kind, detail: view.verb === 'save' ? m.mobile_tool_sheet_saved() : m.mobile_tool_sheet_read_note(),
      copyText: `# ${view.note.title}\n\n${view.note.body}`, note: { id: view.note.id, layer: view.note.layer } };
  }
  if (kind === 'command') {
    const output = withoutExitLine(text);
    // O estado já está na etiqueta do cartão: em cima fica só o tempo.
    return { ...base, kind, detail: elapsed(use, result), copyText: output || str(input.command), longOutput: output.split('\n').length > OUTPUT_MAX };
  }
  if (kind === 'edit') {
    const edits = extractEdits(name, input);
    return { ...base, kind, copyText: edits ? edits.map((e) => e.newText).join('\n\n') : text };
  }
  if (kind === 'agent') return { ...base, kind, detail: str(input.subagent_type) || base.detail, copyText: agentReport(raw) };
  if (kind === 'web') {
    const links = webLinks(raw);
    return { ...base, kind, detail: links.length ? sourcesCount(links.length) : base.detail,
      copyText: links.length ? links.map((l) => `${l.title} — ${l.url}`).join('\n') : text };
  }
  if (kind === 'question') {
    const qa = questionAnswers(input, raw);
    if (!qa.length) kind = 'other';
    else return { ...base, kind, copyText: qa.map((q) => `${q.question}\n${q.answer}`).join('\n\n') };
  }
  if (kind === 'read') {
    const n = text ? text.split('\n').length : 0;
    return { ...base, kind, detail: n ? (n === 1 ? m.formato_linha_1() : m.formato_linhas({ n })) : base.detail };
  }
  return { ...base, kind };
}

/** Corpo da folha na forma da ferramenta. */
export function SheetBody({ model, ...p }: SheetInput & { model: SheetModel }) {
  switch (model.kind) {
    case 'memory': return <MemoryBody {...p} />;
    case 'command': return <CommandBody {...p} />;
    case 'script': return <ScriptBody {...p} />;
    case 'edit': return <EditBody {...p} />;
    case 'read': return <ReadBody {...p} />;
    case 'agent': return <AgentBody {...p} />;
    case 'web': return <WebBody {...p} />;
    case 'question': return <QuestionBody {...p} />;
    default: return <OtherBody {...p} />;
  }
}

/** Desfecho de uma chamada sem saída: rodando, falhou sem texto ou só "pronto". */
function Outcome({ use, result, phase }: SheetInput) {
  const { theme } = useUnistyles();
  const text = phase === 'pending' ? m.formato_rodando({ n: 1 }) : summarizeToolResult(result, use.tool_name);
  return text ? <Caption color={phase === 'error' ? theme.tokens.status.error : undefined}>{text}</Caption> : null;
}

function noteMeta(note: MemorySheetNote): string {
  return [noteWhen(note.updatedAt), note.revision ? m.mobile_tool_sheet_version({ n: note.revision }) : ''].filter(Boolean).join(' · ');
}

function MemoryBody(p: SheetInput) {
  const { use, result, onOpenNote } = p;
  const { theme } = useUnistyles();
  const view = memoryToolView(use.tool_name, use.tool_input, result?.result);
  if (!view) return <OtherBody {...p} />;
  if (view.verb === 'forget') {
    return <Card><CardTop tag={m.mobile_tool_sheet_forgot()} tone="error" /><Title>{view.id}</Title></Card>;
  }
  if (view.verb === 'search') {
    const query = str(use.tool_input?.query);
    return (
      <Card>
        <CardTop tag={notesCount(view.notes.length)} />
        {query ? <Title>{`“${query}”`}</Title> : null}
        {view.notes.map((n) => {
          const tag = kindTag(n.kind as MemoryNote['kind']);
          const sub = [layerName(n.layer), tag.text, n.revision ? m.mobile_tool_sheet_version({ n: n.revision }) : ''].filter(Boolean).join(' · ');
          return <LinkRow key={n.id} title={n.title} subtitle={sub} preview={plainMarkdown(n.body)}
            onPress={onOpenNote ? () => onOpenNote({ id: n.id, layer: n.layer }) : undefined} />;
        })}
      </Card>
    );
  }
  const { note, related } = view;
  const tag = kindTag(note.kind as MemoryNote['kind']);
  return (
    <>
      <Card>
        <CardTop tag={tag.text} tone={tag.tone} meta={layerName(note.layer)} />
        <Title>{note.title}</Title>
        <Summary label={m.mobile_tool_sheet_in_one_sentence()} text={firstSentence(note.body)} />
        {note.body ? <Prose markdown={note.body} /> : null}
        <Signature text={noteMeta(note)} />
      </Card>
      {related.length ? (
        <View>
          <SectionLabel>{m.mobile_tool_sheet_linked()}</SectionLabel>
          {related.map((r) => (
            <LinkRow key={r.id} title={r.title} subtitle={layerName(r.layer)} onPress={onOpenNote ? () => onOpenNote({ id: r.id, layer: r.layer }) : undefined} />
          ))}
        </View>
      ) : null}
      {note.evidence ? (
        <View>
          <SectionLabel>{m.mobile_tool_sheet_evidence()}</SectionLabel>
          <Text selectable style={[styles.evidence, { color: theme.tokens.text.secondary }]}>{note.evidence}</Text>
        </View>
      ) : null}
    </>
  );
}

function commandTag(phase: ToolPhase, output: string | null | undefined): { text: string; tone: TagTone } {
  if (phase === 'pending') return { text: m.mobile_tool_sheet_running(), tone: 'accent' };
  const code = exitCode(output);
  if (phase === 'error') return { text: code === null ? m.mobile_tool_sheet_failed() : m.mobile_tool_sheet_exit_failed({ n: code }), tone: 'error' };
  return { text: m.mobile_tool_sheet_exit_ok({ n: code ?? 0 }), tone: 'ok' };
}

function CommandBody(p: SheetInput) {
  const { use, result, phase, live, full, onFull } = p;
  const { theme } = useUnistyles();
  const input = use.tool_input ?? {};
  const command = str(input.command) || str(input.cmd) || str(input.code);
  const text = toolResultText(result?.result);
  const output = withoutExitLine(text);
  const tag = commandTag(phase, text);
  const title = str(input.description) || summarizeToolInput(use.tool_name, input);
  return (
    <Card>
      <CardTop tag={tag.text} tone={tag.tone} />
      {title ? <Title>{title}</Title> : null}
      {phase !== 'pending' ? <Summary label={m.mobile_tool_sheet_result()} text={lastUsefulLine(output)} /> : null}
      {command ? <Mono accent>{`$ ${command}`}</Mono> : null}
      {phase === 'pending' && live.text ? (
        <View>
          <Caption>{`${m.tool_saida()} · ${m.tool_saida_ao_vivo()}`}</Caption>
          <OutputBlock text={live.text} full={full} onFull={onFull} max={OUTPUT_MAX} />
        </View>
      ) : null}
      {phase === 'pending' && live.error ? <Caption>{`${m.tool_saida_ao_vivo()} · ${m.quiet_erro_carregar()}: ${live.error}`}</Caption> : null}
      {output.trim()
        ? <OutputBlock text={output} full={full} onFull={onFull} max={OUTPUT_MAX} color={phase === 'error' ? theme.tokens.status.error : undefined} />
        : phase === 'pending' && live.text ? null : <Outcome {...p} />}
    </Card>
  );
}

function ScriptBody(p: SheetInput) {
  const { use, result, phase, full, onFull } = p;
  const { theme } = useUnistyles();
  const input = use.tool_input ?? {};
  const code = str(input.code);
  const text = toolResultText(result?.result);
  const lines = code ? code.split('\n').length : 0;
  return (
    <Card>
      {phase !== 'done' ? <CardTop tag={phaseWord(phase)} tone={phase === 'error' ? 'error' : 'accent'} /> : null}
      <Title>{str(input.description) || summarizeToolInput(use.tool_name, input)}</Title>
      <Summary label={m.mobile_tool_sheet_result()} text={firstSentence(text)} />
      {code ? (
        <Collapsible label={lines === 1 ? m.mobile_tool_sheet_show_code_1() : m.mobile_tool_sheet_show_code({ n: lines })}>
          <Mono accent>{code}</Mono>
        </Collapsible>
      ) : null}
      {text.trim() ? <OutputBlock text={text} full={full} onFull={onFull} color={phase === 'error' ? theme.tokens.status.error : undefined} /> : <Outcome {...p} />}
    </Card>
  );
}

function EditBody(p: SheetInput) {
  const { use, result, phase, cwd } = p;
  const { theme } = useUnistyles();
  const edits = useMemo(() => extractEdits(use.tool_name, use.tool_input), [use]);
  const paths = useMemo(() => extractEditPaths(use.tool_name, use.tool_input), [use]);
  const counts = useMemo(() => (edits ? editCounts(edits) : null), [edits]);
  const file = paths?.[0] || extractFilePath(use.tool_input);
  const several = !!paths && new Set(paths).size > 1;
  const created = !!edits && edits.every((e) => !e.oldText);
  const tag = phase === 'error' ? { text: m.mobile_tool_sheet_failed(), tone: 'error' as const }
    : created && use.tool_name === 'Write' ? { text: m.mobile_tool_sheet_new_file(), tone: 'ok' as const }
      : counts ? { text: `+${counts.add} −${counts.del}`, tone: 'accent' as const } : null;
  return (
    <Card>
      <CardTop tag={tag?.text} tone={tag?.tone} />
      <Title>{several ? [...new Set(paths!.map(fileName))].join(', ') : fileName(file)}</Title>
      {!several ? <PathLine parts={pathParts(file, cwd)} /> : null}
      {phase === 'error' && result?.result ? <Mono color={theme.tokens.status.error}>{toolResultText(result.result)}</Mono> : null}
      {edits ? edits.map((e, i) => (
        <View key={i} style={styles.edit}>
          {several ? <Text style={[styles.file, { color: theme.tokens.text.secondary }]}>{paths?.[i]}</Text> : null}
          <EditDiff oldText={e.oldText} newText={e.newText} />
        </View>
      )) : <Mono>{JSON.stringify(use.tool_input ?? {}, null, 2)}</Mono>}
    </Card>
  );
}

function ReadBody(p: SheetInput) {
  const { use, result, phase, cwd, full, onFull } = p;
  const { theme } = useUnistyles();
  const file = extractFilePath(use.tool_input);
  const text = toolResultText(result?.result);
  return (
    <Card>
      <Title>{fileName(file)}</Title>
      <PathLine parts={pathParts(file, cwd)} />
      {text.trim() ? <OutputBlock text={text} full={full} onFull={onFull} max={40} color={phase === 'error' ? theme.tokens.status.error : undefined} /> : <Outcome {...p} />}
    </Card>
  );
}

function AgentBody(p: SheetInput) {
  const { use, result } = p;
  const input = use.tool_input ?? {};
  const report = agentReport(result?.result);
  const prompt = str(input.prompt) || str(input.message);
  return (
    <Card>
      <CardTop tag={m.mobile_tool_sheet_report()} />
      <Title>{str(input.description) || summarizeToolInput(use.tool_name, input)}</Title>
      <Summary label={m.mobile_tool_sheet_in_one_sentence()} text={firstSentence(report)} />
      {prompt ? <Collapsible label={m.mobile_tool_sheet_request()}><Prose markdown={prompt} /></Collapsible> : null}
      {report ? <Prose markdown={report} /> : <Outcome {...p} />}
    </Card>
  );
}

function WebBody(p: SheetInput) {
  const { use, result } = p;
  const input = use.tool_input ?? {};
  const query = str(input.query);
  const url = str(input.url);
  const links = webLinks(result?.result);
  const shown = links.length ? links : url ? webLinks(url) : [];
  const fetched = use.tool_name === 'WebFetch' ? toolResultText(result?.result) : '';
  return (
    <Card>
      <Title>{query ? `“${query}”` : url || summarizeToolInput(use.tool_name, input)}</Title>
      {shown.map((l) => <LinkRow key={l.url} title={l.title} subtitle={l.domain} onPress={() => openTextLink(l.url)} />)}
      {fetched.trim() ? <Prose markdown={fetched} /> : !shown.length ? <Outcome {...p} /> : null}
    </Card>
  );
}

function QuestionBody(p: SheetInput) {
  const { use, result } = p;
  const { theme } = useUnistyles();
  const qa = questionAnswers(use.tool_input, result?.result);
  const answered = qa.some((q) => q.answer);
  return (
    <Card>
      <CardTop tag={answered ? m.mobile_tool_sheet_answered() : m.mobile_tool_sheet_no_answer()} tone={answered ? 'ok' : 'plain'} />
      {qa.map((q, i) => (
        <View key={i} style={styles.question}>
          <Title>{q.question}</Title>
          {q.options.map((o) => (
            <View key={o} style={styles.option}>
              <Icon name={o === q.answer ? 'Check' : 'Circle'} size={14} color={o === q.answer ? theme.tokens.accent.base : theme.tokens.text.muted} />
              <Text style={[styles.optionText, { color: o === q.answer ? theme.tokens.text.primary : theme.tokens.text.secondary }]}>{o}</Text>
            </View>
          ))}
          {q.answer && !q.options.includes(q.answer) ? <Summary label={m.mobile_tool_sheet_result()} text={q.answer} /> : null}
        </View>
      ))}
    </Card>
  );
}

function OtherBody(p: SheetInput) {
  const { use, result, phase } = p;
  const { theme } = useUnistyles();
  const input = use.tool_input ?? {};
  const data = parseToolJson(result?.result);
  const text = toolResultText(result?.result);
  const title = hangarToolName(use.tool_name) ?? nomeFerramenta(use.tool_name);
  let body: ReactNode;
  if (phase === 'error') body = text.trim() ? <Mono color={theme.tokens.status.error}>{text}</Mono> : <Outcome {...p} />;
  else if (data !== undefined) body = <JsonView entries={jsonEntries(data)} />;
  else body = text.trim() ? <Prose markdown={text} /> : <Outcome {...p} />;
  return (
    <Card>
      <Title>{title}</Title>
      {Object.keys(input).length ? (
        <Collapsible label={m.mobile_tool_sheet_input()}><JsonView entries={jsonEntries(input)} /></Collapsible>
      ) : null}
      {body}
    </Card>
  );
}

/** A vista crua: entrada em JSON e saída como chegou. */
export function RawBody({ use, result, phase, live }: SheetInput) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.raw}>
      <SectionLabel>{m.mobile_tool_sheet_input()}</SectionLabel>
      <Mono accent>{JSON.stringify(use.tool_input ?? {}, null, 2)}</Mono>
      <SectionLabel>{phase === 'pending' && live.text ? `${m.tool_saida()} · ${m.tool_saida_ao_vivo()}` : m.tool_saida()}</SectionLabel>
      {phase === 'pending' && live.text ? <Mono accent>{live.text}</Mono> : null}
      {result?.result
        ? <Mono color={phase === 'error' ? theme.tokens.status.error : theme.tokens.text.primary}>{result.result}</Mono>
        : <Outcome use={use} result={result} phase={phase} live={live} full={false} onFull={() => {}} />}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  evidence: { fontSize: theme.base.text.sm, lineHeight: 21 },
  edit: { gap: theme.base.space[1] },
  file: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs },
  question: { gap: theme.base.space[2] },
  option: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 28 },
  optionText: { fontSize: theme.base.text.sm, flex: 1 },
  raw: { gap: theme.base.space[2] },
}));
