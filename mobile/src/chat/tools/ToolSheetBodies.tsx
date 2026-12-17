import { useMemo, type ReactNode } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  agentReport, basename, editCounts, exitCode, extractEditPaths, extractEdits, extractFilePath, firstSentence, formatElapsed, hangarToolName,
  jsonEntries, lastUsefulLine, memoryPlaceName, memoryToolView, nomeFerramenta, parseToolJson, pathParts, plainMarkdown, questionAnswers,
  summarizeToolInput, summarizeToolResult, toolResultText, toolSheetKind, webLinks, withoutExitLine, type ChatEvent, type MemoryNote,
  type MemorySheetNote, type MemoryToolProject, type MemoryToolView, type QuestionAnswer, type ToolPhase, type WebLink,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { kindTag, noteWhen } from '../../features/privateMemory/notesModel';
import type { TagTone } from '../../features/privateMemory/pageParts';
import { Icon } from '../../ui/Icon';
import { openTextLink } from '../openTextLink';
import { EditDiff } from './EditDiff';
import {
  Caption, Card, CardTop, Collapsible, JsonView, LinkRow, Mono, OutputBlock, PathLine, Prose, SectionLabel, Signature, Summary, Title,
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
  onOpenNote?: (note: SheetNoteRef) => void;
}

/** Nota que "Abrir na Memória" abre; `project` vem do resultado e abre o projeto direto, sem adivinhar pela pasta. */
export interface SheetNoteRef { id: string; layer: string; project?: MemoryToolProject | null }

/** Uma chamada já lida: o que a barra de baixo, o rótulo de cima e o corpo desenham. */
interface SheetBase {
  label: string;
  detail: string;
  copyText: string;
  /** Nota que "Abrir na Memória" abre. */
  note: SheetNoteRef | null;
  /** Saída longa o bastante para "Saída inteira". */
  longOutput: boolean;
  /** Texto do resultado, sem o embrulho de MCP. */
  text: string;
}
export type SheetModel = SheetBase & (
  | { kind: 'memory'; view: MemoryToolView; /** Prévia de cada nota da busca, na ordem de `view.notes`. */ previews: string[] }
  | { kind: 'command'; output: string; exit: number | null }
  | { kind: 'agent'; report: string }
  | { kind: 'web'; links: WebLink[] }
  | { kind: 'question'; qa: QuestionAnswer[] }
  | { kind: 'other'; data: unknown }
  | { kind: 'script' }
  | { kind: 'edit' }
  | { kind: 'read' }
);
type Model<K extends SheetModel['kind']> = Extract<SheetModel, { kind: K }>;

const str = (v: unknown) => (typeof v === 'string' ? v : '');
const OUTPUT_MAX = 20;

export function layerName(layer: string): string {
  return layer === 'pessoal' || layer === 'conhecimento' ? memoryPlaceName(layer) : m.mobile_tool_sheet_layer_project();
}

function elapsed(use: ChatEvent, result: ChatEvent | null): string {
  return typeof use.ts === 'number' && typeof result?.ts === 'number' && result.ts >= use.ts ? formatElapsed(result.ts - use.ts) : '';
}

function phaseWord(phase: ToolPhase): string {
  return phase === 'pending' ? m.mobile_tool_sheet_running() : phase === 'error' ? m.mobile_tool_sheet_failed() : m.mobile_tool_sheet_done();
}

function kindLabel(kind: SheetModel['kind'], name: string | null | undefined): string {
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

const PREVIEW_MAX = 800;

export function sheetModel(use: ChatEvent, result: ChatEvent | null, phase: ToolPhase): SheetModel {
  const name = use.tool_name;
  const input = use.tool_input ?? {};
  const raw = result?.result ?? '';
  const text = toolResultText(raw);
  const kind = toolSheetKind(name);
  const base: SheetBase = { label: kindLabel(kind, name), detail: elapsed(use, result) || phaseWord(phase), copyText: text, note: null, longOutput: false, text };
  const other = (): SheetModel => ({ ...base, kind: 'other', data: parseToolJson(raw) });
  if (kind === 'memory') {
    const view = memoryToolView(name, input, raw);
    if (!view) return other();
    const memory = { ...base, kind, view, previews: [] as string[] };
    if (view.verb === 'forget') return { ...memory, detail: m.mobile_tool_sheet_forgot(), copyText: view.id };
    if (view.verb === 'search') {
      return { ...memory, detail: notesCount(view.notes.length), copyText: view.notes.map((n) => n.title).join('\n'),
        previews: view.notes.map((n) => plainMarkdown(n.body.slice(0, PREVIEW_MAX))) };
    }
    return { ...memory, detail: view.verb === 'save' ? m.mobile_tool_sheet_saved() : m.mobile_tool_sheet_read_note(),
      copyText: `# ${view.note.title}\n\n${view.note.body}`, note: { id: view.note.id, layer: view.note.layer, project: view.project } };
  }
  if (kind === 'command') {
    const output = withoutExitLine(text);
    // O estado já está na etiqueta do cartão: em cima fica só o tempo.
    return { ...base, kind, output, exit: exitCode(text), detail: elapsed(use, result), copyText: output || commandOf(input),
      longOutput: output.split('\n').length > OUTPUT_MAX };
  }
  if (kind === 'edit') {
    const edits = extractEdits(name, input);
    return { ...base, kind, copyText: edits ? edits.map((e) => e.newText).join('\n\n') : text };
  }
  if (kind === 'agent') {
    const report = agentReport(raw);
    return { ...base, kind, report, detail: str(input.subagent_type) || base.detail, copyText: report };
  }
  if (kind === 'web') {
    const found = webLinks(raw);
    const url = str(input.url);
    return { ...base, kind, links: found.length ? found : url ? webLinks(url) : [], detail: found.length ? sourcesCount(found.length) : base.detail,
      copyText: found.length ? found.map((l) => `${l.title} — ${l.url}`).join('\n') : text };
  }
  if (kind === 'question') {
    const qa = questionAnswers(input, raw);
    return qa.length ? { ...base, kind, qa, copyText: qa.map((q) => `${q.question}\n${q.answer}`).join('\n\n') } : other();
  }
  if (kind === 'read') {
    const n = text ? text.split('\n').length : 0;
    return { ...base, kind, detail: n ? (n === 1 ? m.formato_linha_1() : m.formato_linhas({ n })) : base.detail };
  }
  return kind === 'other' ? other() : { ...base, kind };
}

type BodyProps<K extends SheetModel['kind']> = SheetInput & { model: Model<K> };

/** Corpo da folha na forma da ferramenta. */
export function SheetBody({ model, ...p }: SheetInput & { model: SheetModel }) {
  switch (model.kind) {
    case 'memory': return <MemoryBody {...p} model={model} />;
    case 'command': return <CommandBody {...p} model={model} />;
    case 'script': return <ScriptBody {...p} model={model} />;
    case 'edit': return <EditBody {...p} model={model} />;
    case 'read': return <ReadBody {...p} model={model} />;
    case 'agent': return <AgentBody {...p} model={model} />;
    case 'web': return <WebBody {...p} model={model} />;
    case 'question': return <QuestionBody {...p} model={model} />;
    case 'other': return <OtherBody {...p} model={model} />;
  }
}

/** Desfecho de uma chamada sem saída: rodando, falhou sem texto ou só "pronto". */
function Outcome({ use, result, phase }: Pick<SheetInput, 'use' | 'result' | 'phase'>) {
  const { theme } = useUnistyles();
  const text = phase === 'pending' ? m.formato_rodando({ n: 1 }) : summarizeToolResult(result, use.tool_name);
  return text ? <Caption color={phase === 'error' ? theme.tokens.status.error : undefined}>{text}</Caption> : null;
}

function noteMeta(note: MemorySheetNote): string {
  return [noteWhen(note.updatedAt), note.revision ? m.mobile_tool_sheet_version({ n: note.revision }) : ''].filter(Boolean).join(' · ');
}

function MemoryBody({ use, model, cwd, onOpenNote }: BodyProps<'memory'>) {
  const { theme } = useUnistyles();
  const { view } = model;
  if (view.verb === 'forget') {
    return <Card><CardTop tag={m.mobile_tool_sheet_forgot()} tone="error" /><Title>{view.id}</Title></Card>;
  }
  if (view.verb === 'search') {
    const query = str(use.tool_input?.query);
    return (
      <Card>
        <CardTop tag={notesCount(view.notes.length)} />
        {query ? <Title>{`“${query}”`}</Title> : null}
        {view.notes.map((n, i) => {
          const tag = kindTag(n.kind as MemoryNote['kind']);
          const sub = [layerName(n.layer), tag.text, n.revision ? m.mobile_tool_sheet_version({ n: n.revision }) : ''].filter(Boolean).join(' · ');
          return <LinkRow key={n.id} title={n.title} subtitle={sub} preview={model.previews[i]}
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
        <CardTop tag={tag.text} tone={tag.tone} meta={view.project ? m.native_tool_memory_layer_project({ projeto: view.project.label }) : layerName(note.layer)} />
        <Title>{note.title}</Title>
        <Summary label={m.mobile_tool_sheet_in_one_sentence()} text={firstSentence(note.body)} />
        {note.body ? <Prose markdown={note.body} /> : null}
        <Signature text={noteMeta(note)} />
      </Card>
      {related.length ? (
        <View>
          <SectionLabel>{m.mobile_tool_sheet_linked()}</SectionLabel>
          {related.map((r) => {
            // Nota de projeto sem o projeto no resultado nem pasta da sessão abriria no projeto errado: fica parada.
            const unknownProject = r.layer === 'projeto' && !view.project && !cwd;
            const open = onOpenNote && !unknownProject ? () => onOpenNote({ id: r.id, layer: r.layer, project: r.layer === 'projeto' ? view.project : null }) : undefined;
            return <LinkRow key={r.id} title={r.title} subtitle={layerName(r.layer)} onPress={open} />;
          })}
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

function commandTag(phase: ToolPhase, code: number | null): { text: string; tone: TagTone } {
  if (phase === 'pending') return { text: m.mobile_tool_sheet_running(), tone: 'accent' };
  if (phase === 'error') return { text: code === null ? m.mobile_tool_sheet_failed() : m.mobile_tool_sheet_exit_failed({ n: code }), tone: 'error' };
  // Sem `Exit code N` na saída o código não é conhecido: não se inventa o 0.
  return { text: code === null ? m.mobile_tool_sheet_done() : m.mobile_tool_sheet_exit_ok({ n: code }), tone: 'ok' };
}

/** O comando da chamada: texto, ou a lista de argumentos que alguns agentes gravam (`["bash", "-lc", "…"]`). */
function commandOf(input: Record<string, unknown>): string {
  const c = input.command;
  if (Array.isArray(c) && c.every((x) => typeof x === 'string')) return c.join(' ');
  return str(c) || str(input.cmd) || str(input.code);
}

function CommandBody(p: BodyProps<'command'>) {
  const { use, phase, live, full, onFull, model: { output, exit } } = p;
  const { theme } = useUnistyles();
  const input = use.tool_input ?? {};
  const command = commandOf(input);
  const tag = commandTag(phase, exit);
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
          <OutputBlock text={live.text} full={full} onFull={onFull} max={OUTPUT_MAX} tail />
        </View>
      ) : null}
      {phase === 'pending' && live.error ? <Caption>{`${m.tool_saida_ao_vivo()} · ${m.quiet_erro_carregar()}: ${live.error}`}</Caption> : null}
      {output.trim()
        ? <OutputBlock text={output} full={full} onFull={onFull} max={OUTPUT_MAX} color={phase === 'error' ? theme.tokens.status.error : undefined} />
        : phase === 'pending' && live.text ? null : <Outcome {...p} />}
    </Card>
  );
}

function ScriptBody(p: BodyProps<'script'>) {
  const { use, phase, full, onFull, model: { text } } = p;
  const { theme } = useUnistyles();
  const input = use.tool_input ?? {};
  const code = str(input.code);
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

function EditBody({ use, phase, cwd, model: { text } }: BodyProps<'edit'>) {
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
      <Title>{several ? [...new Set(paths!.map(basename))].join(', ') : basename(file)}</Title>
      {!several ? <PathLine parts={pathParts(file, cwd)} /> : null}
      {phase === 'error' && text ? <Mono color={theme.tokens.status.error}>{text}</Mono> : null}
      {edits ? edits.map((e, i) => (
        <View key={i} style={styles.edit}>
          {several ? <Text style={[styles.file, { color: theme.tokens.text.secondary }]}>{paths?.[i]}</Text> : null}
          <EditDiff oldText={e.oldText} newText={e.newText} />
        </View>
      )) : <Mono>{JSON.stringify(use.tool_input ?? {}, null, 2)}</Mono>}
    </Card>
  );
}

function ReadBody(p: BodyProps<'read'>) {
  const { use, phase, cwd, full, onFull, model: { text } } = p;
  const { theme } = useUnistyles();
  const file = extractFilePath(use.tool_input) || str(use.tool_input?.['notebook_path']);
  return (
    <Card>
      <Title>{basename(file)}</Title>
      <PathLine parts={pathParts(file, cwd)} />
      {text.trim() ? <OutputBlock text={text} full={full} onFull={onFull} max={40} color={phase === 'error' ? theme.tokens.status.error : undefined} /> : <Outcome {...p} />}
    </Card>
  );
}

function AgentBody(p: BodyProps<'agent'>) {
  const { use, model: { report } } = p;
  const input = use.tool_input ?? {};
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

function WebBody(p: BodyProps<'web'>) {
  const { use, model: { links, text } } = p;
  const input = use.tool_input ?? {};
  const query = str(input.query);
  const url = str(input.url);
  const fetched = use.tool_name === 'WebFetch' ? text : '';
  return (
    <Card>
      <Title>{query ? `“${query}”` : url || summarizeToolInput(use.tool_name, input)}</Title>
      {links.map((l) => <LinkRow key={l.url} title={l.title} subtitle={l.domain} onPress={() => openTextLink(l.url)} />)}
      {fetched.trim() ? <Prose markdown={fetched} /> : !links.length ? <Outcome {...p} /> : null}
    </Card>
  );
}

function QuestionBody({ model: { qa } }: BodyProps<'question'>) {
  const { theme } = useUnistyles();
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

function OtherBody(p: BodyProps<'other'>) {
  const { use, phase, model: { data, text } } = p;
  const { theme } = useUnistyles();
  const title = hangarToolName(use.tool_name) ?? nomeFerramenta(use.tool_name);
  const entries = useMemo(() => (phase !== 'error' && data !== undefined ? jsonEntries(data) : null), [phase, data]);
  const inputEntries = useMemo(() => (use.tool_input && Object.keys(use.tool_input).length ? jsonEntries(use.tool_input) : null), [use.tool_input]);
  let body: ReactNode;
  if (phase === 'error') body = text.trim() ? <Mono color={theme.tokens.status.error}>{text}</Mono> : <Outcome {...p} />;
  else if (entries) body = <JsonView entries={entries} />;
  // Texto que não é JSON é saída crua da ferramenta, não markdown: em mono, cortado como as outras saídas.
  else body = text.trim() ? <OutputBlock text={text} full={p.full} onFull={p.onFull} /> : <Outcome {...p} />;
  return (
    <Card>
      <Title>{title}</Title>
      {inputEntries ? (
        <Collapsible label={m.mobile_tool_sheet_input()}><JsonView entries={inputEntries} /></Collapsible>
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
        : <Outcome use={use} result={result} phase={phase} />}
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
