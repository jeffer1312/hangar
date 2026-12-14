import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { View } from 'react-native';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { useUnistyles } from 'react-native-unistyles';
import { setStringAsync } from 'expo-clipboard';
import { memoryCorrection, memoryMetadata, projectMemory, type MemoryNote, type MemoryPreview, type MemoryResults, type MemorySemantic, type MemoryScope, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { MachineGroup, MachineField, MachineHelp, MachineRow } from '../machines/MachineRows';
import { PlainRow, SwitchRow } from '../dream/rows';
import { TourAnchor } from '../tour/TourAnchor';
import { SyncPanel } from './SyncPanel';
import { DecisionPanel } from './DecisionPanel';
import { SemanticSearch } from './SemanticSearch';

type Draft = {title:string; body:string};
type Import = {markdown:string; preview?:MemoryPreview; selected:string[]};

export function Notes({server,scope}: {server:Server;scope:MemoryScope}) {
  const [epoch, setEpoch] = useState(0);
  const api = useMemo(() => projectMemory(server,scope), [server,scope.session,scope.lifecycle_id,epoch]);
  const [list,setList] = useState<MemoryResults>();
  const [listChanged,setListChanged] = useState(false);
  const [note,setNote] = useState<MemoryNote | null>(null);
  const [draft,setDraft] = useState<Draft>();
  const [history,setHistory] = useState<MemoryNote[]>([]);
  const [confirm,setConfirm] = useState(false);
  const [reviewing,setReviewing] = useState(false);
  const [transfer,setTransfer] = useState<Import>();
  const [teamSeed, setTeamSeed] = useState<MemoryNote | null>();
  const [batch,setBatch] = useState<string>();
  const [syncOpen, setSyncOpen] = useState(false);
  const [notice,setNotice] = useState<string>();
  const [query,setQuery] = useState('');
  const [busy,setBusy] = useState(false);
  const [error,setError] = useState<string>();
  const [invalidDraft, setInvalidDraft] = useState(false);
  const active = useRef(false);
  const pending = useRef(false);
  const scopeGen = useRef(0);
  const semanticRefreshQueued = useRef(false);

  const runSemanticRefresh = useCallback(async () => {
    const result = await api.semanticStatus();
    if (!active.current) return;
    setList((prev) => (prev ? { ...prev, semantic: result.semantic } : prev));
  }, [api]);

  const request = useCallback(async (act:()=>Promise<void>, operation?: 'save' | 'semantic')=>{
    if (!active.current || pending.current) return;
    const g = scopeGen.current;
    pending.current=true;
    setBusy(true);
    setReviewing(false);
    setError(undefined);
    setInvalidDraft(false);
    setNotice(undefined);
    let fatalError = false;
    try { await act(); }
    catch (failure) {
      if (g !== scopeGen.current) return;
      const {code, status} = (failure as {code?:string; status?:number}) ?? {};
      if (operation === 'semantic' && code !== 'memory_scope_changed' && (status !== 409 || code === 'memory_conflict')) {
        setError(m.memory_semantic_failure());
      } else if (code === 'memory_invalid' && operation === 'save') setInvalidDraft(true);
      else if (code === 'memory_conflict') setError(m.memory_beta_conflict());
      else {
        fatalError = true;
        setSyncOpen(false);
        setTeamSeed(undefined);
        setList(undefined);
        setNote(null);
        setHistory([]);
        setDraft(undefined);
        setTransfer(undefined);
        setBatch(undefined);
        setConfirm(false);
        setError(code === 'memory_private' ? m.memory_sync_private()
          : status === 409 || code === 'memory_scope_changed' ? m.memory_beta_scope_changed() : m.memory_beta_load_error());
      }
    } finally {
      pending.current=false;
      if (g === scopeGen.current) {
        setBusy(false);
        if (semanticRefreshQueued.current && active.current && !fatalError) {
          semanticRefreshQueued.current = false;
          void request(runSemanticRefresh, 'semantic');
        } else if (fatalError) {
          semanticRefreshQueued.current = false;
        }
      }
    }
  }, [runSemanticRefresh]);

  const refreshSemantic = useCallback(() => {
    if (pending.current) {
      semanticRefreshQueued.current = true;
      return;
    }
    void request(runSemanticRefresh, 'semantic');
  }, [request, runSemanticRefresh]);
  const search = useCallback(async (text:string, submitted?:MemorySemantic) => {
    const result=await api.search(text, submitted);
    setListChanged(false);
    setList(text.trim() ? result : {...result, search_mode:undefined});
    setNote(null);
    setHistory([]);
    setConfirm(false);
    setDraft(undefined);
  }, [api]);
  // Voltar às notas não deve enviar outro pedido pago nem o texto ainda em edição.
  const reload = () => {
    setQuery('');
    return search('');
  };
  const back = () => {
    if (listChanged) void request(reload);
    else {
      setNote(null);
      setHistory([]);
      setError(undefined);
    }
  };
  useEffect(()=>{
    scopeGen.current++;
    active.current=true;
    semanticRefreshQueued.current=false;
    void request(()=>search(''));
    return ()=>{active.current=false; scopeGen.current++; semanticRefreshQueued.current=false;};
  },[search,request]);
  const read=(id:string)=>void request(async()=>{
    setNote((await api.read(id)).note);
    setHistory([]);
    setConfirm(false);
  });
  const status = <>
    {list?.scope_id ? <MachineHelp>{m.memory_beta_project_id({id: list.scope_id.slice(0, 8)})}</MachineHelp> : null}
    {busy || (!list && !error) ? <MachineHelp>{m.comum_carregando()}</MachineHelp> : null}
    {error ? <MachineGroup><PlainRow title={m.memory_beta_notes()} error={error}/>
      <MachineRow title={m.memory_beta_reload()} action disabled={busy} onPress={()=>{
        setTransfer(undefined);
        setBatch(undefined);
        setConfirm(false);
        setHistory([]);
        setList(undefined);
        setNote(null);
        setDraft(undefined);
        setQuery('');
        setEpoch(value => value + 1);
      }}/></MachineGroup> : null}
    {notice ? <MachineHelp>{notice}</MachineHelp> : null}
  </>;
  if (syncOpen && list?.sync_supported) return <>{status}
    <SyncPanel api={api} busy={busy} request={request} onBack={() => {
      setSyncOpen(false);
      void request(reload);
    }} renderBody={text => <Body text={text} />} />
  </>;
  if (teamSeed !== undefined && list?.team_supported) return <>{status}
    <DecisionPanel api={api} busy={busy} request={request} seed={teamSeed} onBack={() => setTeamSeed(undefined)} />
  </>;
  if (transfer) return <>{status}
    <MachineGroup>
      {transfer.preview ? <>
        {!transfer.preview.entries.length ? <PlainRow title={m.memory_beta_preview_empty()}/> : null}
        {transfer.preview.entries.map(entry=><View key={entry.id}>
          <SwitchRow title={entry.title} value={transfer.selected.includes(entry.id)} disabled={busy}
            onChange={on=>setTransfer({...transfer,selected:on ? [...transfer.selected,entry.id] : transfer.selected.filter(id=>id!==entry.id)})} />
          <Body text={entry.body}/>
        </View>)}
        <MachineRow title={m.memory_beta_import_save()} action disabled={busy || !transfer.selected.length}
          onPress={()=>void request(async()=>{
            const result=await api.import(transfer.markdown,transfer.preview!.digest,transfer.selected);
            setTransfer(undefined);
            if (result.imported>0) setBatch(result.batch);
            setNotice(m.memory_beta_import_done({count:result.imported}));
            await reload();
          })}/>
      </> : <>
        <MachineField label={m.memory_beta_import_text()} stacked multiline editable={!busy} value={transfer.markdown}
          onChangeText={markdown=>setTransfer({...transfer,markdown})}/>
        <MachineRow title={m.memory_beta_preview()} action disabled={busy||!transfer.markdown.trim()}
          onPress={()=>void request(async()=>setTransfer({...transfer,preview:await api.preview(transfer.markdown)}))}/>
      </>}
      <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={()=>setTransfer(undefined)}/>
    </MachineGroup>
  </>;
  if (draft) return <>{status}<MachineGroup>
    {invalidDraft ? <PlainRow title={m.memory_beta_notes()} error={m.memory_beta_invalid_draft()} /> : null}
    <MachineField label={m.memory_beta_title_field()} value={draft.title} editable={!busy} onChangeText={title=>setDraft({...draft,title})}/>
    <MachineField label={m.memory_beta_body_field()} value={draft.body} editable={!busy} stacked multiline onChangeText={body=>setDraft({...draft,body})}/>
    <MachineRow title={m.memory_beta_save()} action disabled={busy||!draft.title.trim()||!draft.body.trim()}
      onPress={()=>void request(async()=>{
        setNote((await api.save(memoryCorrection(note,draft.title,draft.body))).note);
        setListChanged(true);
        setDraft(undefined);
        setHistory([]);
      }, 'save')}/>
    <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={()=>{setInvalidDraft(false); setDraft(undefined);}}/>
  </MachineGroup></>;
  if (note) return <>{status}
    <Detail note={note}/>
    {confirm ? <MachineGroup>
      <PlainRow title={m.memory_beta_delete()} description={note.title}/>
      <MachineRow title={m.memory_beta_confirm()} action danger disabled={busy}
        onPress={()=>void request(async()=>{await api.forget(note);await reload()})}/>
      <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={()=>setConfirm(false)}/>
    </MachineGroup> : <MachineGroup>
      <MachineRow title={m.memory_beta_edit()} action disabled={busy} onPress={()=>setDraft({title:note.title,body:note.body})}/>
      <MachineRow title={note.pinned ? m.memory_beta_unpin() : m.memory_beta_pin()} action disabled={busy}
        onPress={() => void request(async () => {
          const change = memoryCorrection({ ...note, pinned: !note.pinned }, note.title, note.body);
          setNote((await api.save(change)).note);
          setListChanged(true);
          setHistory([]);
        })} />
      <MachineRow title={m.memory_beta_history()} action disabled={busy} onPress={()=>void request(async()=>setHistory((await api.history(note.id)).notes))}/>
      {list?.team_supported ? <MachineRow title={m.memory_team_from_note()} action disabled={busy}
        onPress={() => { setNotice(undefined); setTeamSeed(note); }} /> : null}
      <MachineRow title={m.memory_beta_forget()} action danger disabled={busy} onPress={()=>setConfirm(true)}/>
      <MachineRow title={m.memory_beta_back()} action disabled={busy} onPress={back}/>
      {note.links?.map(id=><MachineRow key={'link'+id} title={m.memory_beta_links()} value={id} disabled={busy} onPress={()=>read(id)}/>)}
      {note.backlinks?.map(id=><MachineRow key={'back'+id} title={m.memory_beta_backlinks()} value={id} disabled={busy} onPress={()=>read(id)}/>)}
    </MachineGroup>}
    {history.length ? <MachineHelp>{m.memory_beta_history()}</MachineHelp> : null}
    {history.map(item=><Detail key={item.revision} note={item}/>)}
  </>;
  if (!list) return status;
  const semantic = list.semantic;
  const submit = () => void request(() => search(query, semantic));
  return <>{status}
    <MachineGroup>
      <MachineField label={m.memory_beta_search()} placeholder={m.memory_beta_search_hint()} value={query} editable={!busy} onChangeText={setQuery}
        onSubmitEditing={submit}/>
      <MachineRow title={m.memory_beta_search_hint()} action disabled={busy} onPress={submit}/>
      {list.search_mode ? <MachineHelp>{list.search_mode === 'hybrid' ? m.memory_semantic_hybrid()
        : list.search_mode === 'identifier' ? m.memory_semantic_identifier() : m.memory_beta_local()}</MachineHelp> : null}
      {list.notes.map(item=><MachineRow key={item.id} title={item.title} description={memoryMetadata(item)} disabled={busy} onPress={()=>read(item.id)}/>)}
      {!list.notes.length ? <PlainRow title={m.memory_beta_empty()}/> : null}
      <MachineRow title={m.memory_beta_new()} action disabled={busy} onPress={()=>setDraft({title:'',body:''})}/>
    </MachineGroup>
    <MachineGroup>
      {typeof list.paused === 'boolean' ? <SwitchRow title={m.memory_beta_capture()} description={m.memory_beta_capture_hint()}
        value={list.paused} disabled={busy} onChange={paused=>void request(async()=>{
          const result=await api.pause(paused);
          setList({...list, paused:result.paused, semantic:result.semantic});
        })}/> : null}
      {list.team_supported ? <TourAnchor id="settings-memory-team">
        <MachineRow title={m.memory_team_title()} description={m.memory_team_intro()} disabled={busy} onPress={() => {
          setNotice(undefined);
          setReviewing(false);
          setTeamSeed(null);
        }} />
      </TourAnchor> : null}
      {semantic ? <SemanticSearch server={server} status={semantic} busy={busy} paused={list.paused} reviewing={reviewing}
        onCancel={() => setReviewing(false)}
        onRefreshStatus={refreshSemantic}
        onAction={(enabled, firstPrompt) => void request(async () => {
          const result = enabled === undefined ? await api.semanticStatus() : await api.semantic(enabled, semantic, firstPrompt);
          setList({...list, semantic:result.semantic});
          setReviewing(enabled === undefined && !semantic.enabled && !result.semantic.enabled);
        }, 'semantic')}/> : null}
      {list.sync_supported ? <TourAnchor id="settings-memory-sync">
        <MachineRow title={m.memory_sync_title()} description={m.memory_sync_intro()} disabled={busy} onPress={() => {
          setNotice(undefined);
          setReviewing(false);
          setSyncOpen(true);
        }} />
      </TourAnchor> : null}
      <MachineRow title={m.memory_beta_import()} action disabled={busy} onPress={()=>setTransfer({markdown:'',selected:[]})}/>
      <MachineRow title={m.memory_beta_export()} action disabled={busy} onPress={()=>void request(async()=>{
        const {markdown}=await api.export();
        if (active.current && await setStringAsync(markdown)) setNotice(m.memory_beta_exported());
      })}/>
      {batch ? <MachineRow title={m.memory_beta_undo()} action disabled={busy} onPress={()=>void request(async()=>{
        await api.undo(batch);
        setBatch(undefined);
        await reload();
      })}/> : null}
    </MachineGroup>
  </>;
}

function Detail({note}:{note:MemoryNote}) {
  return <MachineGroup>
    <PlainRow title={note.title} description={memoryMetadata(note)}/>
    <Body text={note.body}/>
    <PlainRow title={note.evidence ? m.memory_beta_source({source:note.evidence}) : m.memory_beta_missing_source()}/>
  </MachineGroup>;
}

function Body({text}:{text:string}) {
  const {theme}=useUnistyles();
  const markdown=useMemo(()=>mkMarkdownStyle(theme),[theme]);
  return <View style={{padding:theme.base.space[4]}}><EnrichedMarkdownText markdown={text} markdownStyle={markdown} flavor="github"/></View>;
}
