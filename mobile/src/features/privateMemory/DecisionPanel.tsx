import { useCallback, useEffect, useRef, useState } from 'react';
import { AppState } from 'react-native';
import { setStringAsync } from 'expo-clipboard';
import {
  mayKeepRevision, verifiedRevision, decisionRevision, expireTeam, teamAccount, teamDraft, teamRole,
  type DecisionContent, type MemoryNote, type projectMemory, type TeamDecision, type TeamDraft, type TeamRegistry, type TeamRequest, type TeamStatus,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { PickerRow, PlainRow } from '../dream/rows';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';

type Props = {
  seed: MemoryNote | null;
  api: ReturnType<typeof projectMemory>;
  busy: boolean;
  request: (action: () => Promise<void>) => Promise<void>;
  onBack: () => void;
};
type Confirmation = {label: string; description: string; command: TeamRequest};
type Controls = {busy: boolean; send: (request: TeamRequest) => void; confirm: (next: Confirmation) => void};

export function DecisionPanel({api, busy, request, onBack, seed}: Props) {
  const [status, setStatus] = useState<TeamStatus>();
  const [notice, setNotice] = useState<string>();
  const [error, setError] = useState<string>();
  const [confirmation, confirm] = useState<Confirmation>();
  const [draft, setDraft] = useState<TeamDraft | undefined>(() => seed ? teamDraft(seed) : undefined);
  const [access, setAccess] = useState(false);
  const [recoverable, setRecoverable] = useState(false);
  const [detail, setDetail] = useState<string>();
  const [query, setQuery] = useState('');
  const [submitted, setSubmitted] = useState('');
  const [page, setPage] = useState<number>();
  const epoch = useRef(0);
  const [authorization, renew] = useState(0);

  const clear = useCallback(() => {
    setStatus(previous => previous && expireTeam(previous));
    setDraft(previous => previous?.id ? undefined : previous);
    confirm(undefined);
    setAccess(false);
    setRecoverable(false);
    setNotice(undefined);
    setDetail(undefined);
    setQuery('');
    setSubmitted('');
    setPage(undefined);
  }, []);

  const submit = useCallback((command: TeamRequest, previous?: TeamStatus, editor?: TeamDraft,
    edit?: Pick<TeamDecision, 'id' | 'revision'>) => void request(async () => {
    const generation = epoch.current;
    setError(undefined);
    setNotice(undefined);
    confirm(undefined);
    try {
      const data = await api.team(command, previous?.binding ?? null);
      if (epoch.current !== generation || AppState.currentState !== 'active') return;
      if (editor?.id && command.op !== 'publish'
        && !mayKeepRevision(editor,previous?.registry ?? null,data.registry,command.op === 'preview')) {
        setDraft(undefined);
        if (data.registry) {
          data.registry = {...data.registry, preview:null};
          setError(m.memory_team_conflict());
        }
      }
      setStatus(data);
      setRecoverable(command.op === 'status' && !data.registry);
      if (command.op === 'status' && !data.online) console.info('[memória] Consulta do registro da equipe indisponível');
      if (data.online) renew(n => n + 1);
      setDetail(undefined);
      setAccess((command.op === 'grant' || command.op === 'recover') && !!data.registry);
      if (command.op === 'search') { setSubmitted(command.query); setPage(command.before); }
      else if (command.op !== 'preview') { setQuery(''); setSubmitted(''); setPage(undefined); }
      if (edit) {
        const revision = verifiedRevision(data.registry,edit);
        setDraft(revision);
        if (!revision) setError(m.memory_team_conflict());
      } else if (!data.registry || data.registry.role === 'reader') {
        setDraft(previous => previous?.id ? undefined : previous);
      }
      if (command.op === 'draft') {
        setDraft(undefined);
        if (data.draft) setNotice(m.memory_team_saved());
      } else if (command.op === 'publish' && data.registry) {
        setDraft(undefined);
        setNotice(m.memory_team_published());
      } else if (command.op === 'withdraw' && data.registry) setNotice(m.memory_team_withdrawn());
    } catch (failure) {
      if (epoch.current !== generation) return;
      const {code, status:httpStatus} = (failure as {code?: string; status?:number}) ?? {};
      if (command.op !== 'status' && code === 'memory_invalid') {
        setStatus(s => s?.registry?.preview ? {...s,registry:{...s.registry,preview:null}} : s);
        setError(m.memory_team_invalid());
        return;
      }
      clear();
      if (code === 'memory_scope_changed' || code === 'memory_private' || code === 'memory_disabled') throw failure;
      setRecoverable(command.op === 'status' || command.op === 'recover');
      if (code === 'memory_unknown_project' || httpStatus === 401 || httpStatus === 403) {
        setError(m.memory_team_denied());
      } else if (command.op === 'status') {
        console.info('[memória] Consulta do registro da equipe indisponível', httpStatus);
      } else {
        setError(code === 'memory_conflict' ? m.memory_team_conflict() : m.memory_team_failure());
      }
    }
  }), [api, request, clear]);
  const send = (command: TeamRequest) => submit(command, status, draft);

  useEffect(() => {
    const visibility = AppState.addEventListener('change', state => {
      if (state !== 'active') {
        ++epoch.current;
        console.info('[memória] Consulta da equipe encerrada ao sair da tela');
        clear();
      }
    });
    return () => visibility.remove();
  }, [clear]);
  useEffect(() => {
    if (!status?.online) return;
    // A autorização para exibir o conteúdo vence antes do prazo de uma nova consulta.
    const timeout = setTimeout(() => {
      console.info('[memória] Validade da consulta da equipe encerrada');
      clear();
    }, 60_000);
    return () => clearTimeout(timeout);
  }, [authorization, status?.online, clear]);
  useEffect(() => { submit({op:'status'}); }, [submit]);

  const registry = status?.registry;
  const binding = status?.binding;
  const preview = registry?.preview;
  const decision = registry?.decisions.find(item => item.id === detail);
  const controls = {busy,send,confirm};
  const header = <>
    <MachineGroup>
      <PlainRow title={m.memory_team_title()} description={binding
        ? m.memory_team_binding({...binding, project:binding.project.slice(0,8)}) : undefined} error={error}/>
      {registry ? <PlainRow title={teamAccount(registry)} /> : null}
      <MachineRow title={m.memory_beta_reload()} action disabled={busy} onPress={() => send(draft?.id && (submitted || page != null)
        ? {op:'search',query:submitted,before:page} : {op:'status'})} />
      <MachineRow title={m.memory_beta_back()} action disabled={busy} onPress={onBack} />
    </MachineGroup>
    {notice ? <MachineHelp>{notice}</MachineHelp> : null}
  </>;
  if (!status) return header;
  if (confirmation) return <>{header}<MachineGroup>
    <PlainRow title={confirmation.label} description={confirmation.description}/>
    <MachineRow title={confirmation.label} action disabled={busy} onPress={() => send(confirmation.command)} />
    <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={() => confirm(undefined)}/>
  </MachineGroup></>;
  if (registry && preview) return <>{header}
    <MachineHelp>{m.memory_team_review()}</MachineHelp>
    <MachineGroup><PlainRow title={m.memory_team_audience()} description={registry.audience.map(teamAccount).join('\n')} /></MachineGroup>
    <Content item={preview.draft} />
    <MachineHelp>{m.memory_team_private()}</MachineHelp>
    <MachineGroup>
      <MachineRow title={m.memory_team_publish()} action
        disabled={busy || registry.role === 'reader' || !preview.token || !registry.audience.length}
        onPress={() => send({op:'publish', draft:preview.draft, token:preview.token})} />
      <MachineRow title={m.memory_beta_cancel()} action disabled={busy}
        onPress={() => setStatus({...status,registry:{...registry,preview:null}})} />
    </MachineGroup>
  </>;
  if (draft) return <>{header}<DraftForm {...controls} value={draft} edit={setDraft} saved={!!status.draft}
    publish={!!registry && registry.role !== 'reader'} /></>;
  if (registry && decision) return <>{header}
    <MachineHelp>{decisionRevision(decision)}</MachineHelp>
    <Content item={decision} />
    <MachineGroup>
      {decision.can_revise ? <>
        <MachineRow title={m.memory_team_edit()} action disabled={busy} onPress={() =>
          submit({op:'search',query:submitted,before:page},status,undefined,{id:decision.id,revision:decision.revision})}/>
        <MachineRow title={m.memory_team_withdraw()} action danger disabled={busy} onPress={() => confirm({
          label:m.memory_team_withdraw(), description:m.memory_team_withdrawing(decision),
          command:{op:'withdraw', id:decision.id, expected_revision:decision.revision},
        })}/>
      </> : null}
      <MachineRow title={m.memory_team_list()} action disabled={busy} onPress={() => setDetail(undefined)} />
    </MachineGroup>
  </>;
  const admin = binding?.hosted && registry?.role === 'admin';
  if (registry && admin && access) return <>{header}<Permissions registry={registry} members={status.members} tags={status.membership_tags}
    busy={busy} confirm={confirm} onBack={() => setAccess(false)}
    onCopy={async () => {
      try { setNotice(await setStringAsync(binding.card) ? m.memory_team_copied() : m.memory_team_copy_error()); }
      catch { setNotice(m.memory_team_copy_error()); }
    }}/></>;
  return <>{header}
    {!binding ? <Setup status={status} busy={busy} confirm={confirm} /> : null}
    {registry ? <MachineGroup>
      <MachineField label={m.memory_team_search()} value={query} editable={!busy} onChangeText={setQuery}
        onSubmitEditing={() => send({op:'search', query:query.trim()})} />
      <MachineRow title={m.memory_beta_search()} action disabled={busy} onPress={() => send({op:'search', query:query.trim()})}/>
      {registry.decisions.map(item => <MachineRow key={item.id} title={item.title} description={decisionRevision(item)}
        disabled={busy} onPress={() => setDetail(item.id)} />)}
      {!registry.decisions.length ? <PlainRow title={m.memory_team_empty()} /> : null}
      {registry.next_before != null ? <MachineRow title={m.memory_team_next()} action disabled={busy}
        onPress={() => send({op:'search',query:submitted,before:registry.next_before!})}/> : null}
      {admin ? <MachineRow title={m.memory_team_access()} disabled={busy} onPress={() => setAccess(true)} /> : null}
    </MachineGroup> : null}
    {status.draft ? <MachineGroup>
      <PlainRow title={m.memory_team_draft()} description={status.draft.title} />
      <MachineRow title={m.memory_team_resume()} action disabled={busy} onPress={() => setDraft(status.draft ?? undefined)}/>
      <MachineRow title={m.memory_team_discard()} action danger disabled={busy} onPress={() => confirm({
        command:{op:'draft',draft:null},label:m.memory_team_discard(),description:m.memory_team_discarding(),
      })}/>
    </MachineGroup> : null}
    {registry?.role !== 'reader' || (binding && !binding.hosted) ? <MachineGroup>
      {registry?.role !== 'reader' ? <MachineRow title={m.memory_team_new()} action disabled={busy}
        onPress={() => { setNotice(undefined); setDraft(teamDraft()); }} /> : null}
      {binding?.hosted && recoverable ? <MachineRow title={m.memory_team_recover()} action disabled={busy}
        onPress={() => confirm({command:{op:'recover'},label:m.memory_team_recover(),description:m.memory_team_recover_hint()})} /> : null}
      {binding && !binding.hosted ? <MachineRow title={m.memory_team_leave()} danger action disabled={busy} onPress={() => confirm({
        command:{op:'leave'},label:m.memory_team_leave(),description:m.memory_team_leaving(),
      })} /> : null}
    </MachineGroup> : null}
    <MachineHelp>{m.memory_team_private()}</MachineHelp>
  </>;
}

function Content({item}: {item:DecisionContent}) {
  return <MachineGroup>
    <PlainRow title={item.title} description={item.body}/>
    <PlainRow title={m.memory_team_rationale()} description={item.rationale}/>
    {item.applies_to ? <PlainRow title={m.memory_team_applies()} description={item.applies_to}/> : null}
  </MachineGroup>;
}

function DraftForm({value,edit,busy,send,confirm,publish,saved}: Controls & {
  value:TeamDraft;edit:(draft?:TeamDraft)=>void;publish:boolean;saved:boolean;
}) {
  const draft = {...value,title:value.title.trim(),body:value.body.trim(),rationale:value.rationale.trim(),applies_to:value.applies_to.trim()};
  const valid = draft.title && draft.body && draft.rationale;
  return <>
    {value.id ? <MachineHelp>{m.memory_team_deadline()}</MachineHelp> : null}
    <MachineHelp>{m.memory_team_policy()}</MachineHelp>
    <MachineGroup>
      <MachineField label={m.memory_team_subject()} value={value.title} stacked editable={!busy} onChangeText={title => edit({...value,title})}/>
      <MachineField label={m.memory_team_body()} value={value.body} stacked multiline editable={!busy} onChangeText={body => edit({...value,body})}/>
      <MachineField label={m.memory_team_rationale()} value={value.rationale} stacked multiline editable={!busy} onChangeText={rationale => edit({...value,rationale})}/>
      <MachineField label={m.memory_team_applies()} value={value.applies_to} stacked multiline editable={!busy} onChangeText={applies_to => edit({...value,applies_to})}/>
      {!value.id ? <MachineRow title={m.memory_team_save()} action disabled={busy} onPress={() => saved
        ? confirm({label:m.memory_team_save(),description:m.memory_team_replace(),command:{op:'draft',draft}})
        : send({op:'draft',draft})} /> : null}
      {publish ? <MachineRow title={m.memory_team_preview()} action disabled={busy || !valid}
        description={valid ? undefined : m.memory_team_required()} onPress={() => send({op:'preview',draft})}/> : null}
      <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={() => edit()}/>
    </MachineGroup>
  </>;
}

function Setup({status,busy,confirm}: Pick<Controls,'busy'|'confirm'> & {status:TeamStatus}) {
  const [name,setName] = useState('');
  const [card,setCard] = useState('');
  return <>
    <MachineHelp>{m.memory_team_unbound()}</MachineHelp>
    {status.online ? <>
      {status.organizations.length ? <MachineGroup>
        <MachineField label={m.memory_team_name()} stacked value={name} editable={!busy} onChangeText={setName}/>
        <MachineHelp>{m.memory_team_organization()}</MachineHelp>
        {status.organizations.map(org => <MachineRow key={org.slug} title={org.name} value={m.memory_team_create()}
          disabled={busy || !name.trim()} onPress={() => confirm({label:m.memory_team_create(),
            description:[name.trim(),org.slug,m.memory_team_host(),m.memory_team_connect()].join('\n'),
            command:{op:'create',org:org.slug,name:name.trim()},
          })} />)}
      </MachineGroup> : <MachineHelp>{m.memory_team_orgs_empty()}</MachineHelp>}
      <MachineGroup>
        <MachineHelp>{m.memory_team_trust()}</MachineHelp>
        <MachineField label={m.memory_team_card()} stacked value={card} editable={!busy} onChangeText={setCard}/>
        <MachineRow title={m.memory_team_join()} action disabled={busy || !card.trim()} onPress={() => confirm({
          command:{op:'join',card:card.trim()},label:m.memory_team_join(),description:m.memory_team_connect(),
        })}/>
      </MachineGroup>
    </> : null}
  </>;
}

function Permissions({registry, members, tags, busy, confirm, onCopy, onBack}: Pick<Controls,'busy'|'confirm'> & {
  registry:TeamRegistry; members:string[]; tags:Record<string,string>; onCopy:()=>Promise<void>; onBack:()=>void;
}) {
  const accounts = members.filter(account => account !== registry.account);
  const roles = [null,'reader','publisher'] as const;
  return <>
    <MachineHelp>{m.memory_team_access_hint()}</MachineHelp>
    <MachineGroup>
      <MachineRow title={m.memory_team_copy()} action disabled={busy} onPress={() => void onCopy()} />
      {!accounts.length ? <PlainRow title={m.memory_team_empty_members()}/> : null}
      {accounts.map(account => {
        const current = registry.audience.find(person => person.account === account)?.role ?? null;
        const tag = tags?.[account];
        return <PickerRow key={account} title={account} value={teamRole(current)} disabled={busy || !tag}
          options={roles.map(role => ({id:role ?? 'none',title:teamRole(role),selected:current === role}))}
          onPick={id => {
            const role = roles.find(value => (value ?? 'none') === id);
            if (tag && role !== undefined && role !== current) confirm({label:m.memory_team_save_access(),
              description:m.memory_team_change_role({account,role:teamRole(role)}), command:{op:'grant',account,role,membership_tag:tag},
            });
          }}/>
      })}
      <MachineRow title={m.memory_team_list()} action disabled={busy} onPress={onBack}/>
    </MachineGroup>
  </>;
}
