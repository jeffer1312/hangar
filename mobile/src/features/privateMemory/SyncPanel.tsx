import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { memoryMetadata, syncProblem, type MemoryChoice, type MemoryLink, type MemorySync, type projectMemory, type SyncCommand, type SyncReview } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { PickerRow, PlainRow } from '../dream/rows';
import { MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';

type Props = {
  api: ReturnType<typeof projectMemory>;
  busy: boolean;
  request: (action: () => Promise<void>) => Promise<void>;
  onBack: () => void;
  renderBody: (text: string) => ReactNode;
};

export function SyncPanel({ api, busy, request, onBack, renderBody }: Props) {
  const [status, setStatus] = useState<MemorySync>();
  const [review, setReview] = useState<SyncReview>();
  const [notice, setNotice] = useState<string>();
  const [error, setError] = useState<string>();
  const send = useCallback((command: SyncCommand) => void request(async () => {
    setNotice(undefined);
    setError(undefined);
    setReview(undefined);
    try {
      const data = await api.sync(command);
      if (command.op === 'retry') setNotice(m.memory_sync_queued());
      setStatus(data);
    } catch (failure) {
      const { code, status } = (failure as {code?: string; status?: number}) ?? {};
      if (code === 'memory_scope_changed' || status === 403 || (status === 409 && code !== 'memory_conflict')) throw failure;
      setStatus(undefined);
      setError(code === 'memory_invalid' ? m.memory_sync_invalid()
        : code === 'memory_unavailable' ? m.memory_sync_key() : m.memory_sync_failure());
    }
  }), [request, api]);
  useEffect(() => { send({op: 'status'}); }, [send]);

  const header = <MachineGroup>
    <PlainRow title={m.memory_sync_title()} error={error} description={status
      ? status.machine ? m.memory_sync_local(status) : m.memory_sync_missing()
      : undefined} />
    <MachineRow title={m.memory_beta_reload()} action disabled={busy} onPress={() => send({op:'status'})} />
    <MachineRow title={m.memory_beta_back()} action disabled={busy} onPress={onBack} />
  </MachineGroup>;
  if (!status) return header;
  if (review) return <>{header}
    <MachineGroup>
      <PlainRow title={review.label} description={review.description} />
      <MachineRow title={review.label} action danger={review.danger} disabled={busy} onPress={() => send(review.command)} />
      <MachineRow title={m.memory_beta_cancel()} action disabled={busy} onPress={() => setReview(undefined)} />
    </MachineGroup>
  </>;
  return <>{header}
    {notice ? <MachineHelp>{notice}</MachineHelp> : null}
    {status.conflicts.map(conflict => <MachineGroup key={conflict.id}>
      <MachineHelp>{m.memory_sync_conflict()}</MachineHelp>
      {conflict.choices.map(choice => <Version key={choice.hash} choice={choice}
        disabled={busy} onPress={() => setReview({
          command: {op:'resolve', id:conflict.id, hash:choice.hash},
          description:[m.memory_sync_resolving({title:choice.title}), memoryMetadata(choice)].join('\n'), label:m.memory_sync_choose(),
        })}>{renderBody(choice.body)}</Version>)}
    </MachineGroup>)}
    {!status.links.length && status.peers.length ? <MachineHelp>{m.memory_sync_empty()}</MachineHelp> : null}
    {status.links.map(link => <Connection key={link.card} link={link} peers={status.peers.filter(id => id !== status.machine)}
      busy={busy} send={send} />)}
    {!status.peers.length ? <MachineHelp>{m.memory_sync_peers()}</MachineHelp> : null}
    {status.machine || status.hosting ? <MachineGroup>
      <PlainRow title={m.memory_sync_host()} description={m.memory_sync_host_details()} />
      {status.hosting
        ? <MachineRow title={m.memory_sync_stop()} action danger disabled={busy} onPress={() => setReview({
            command:{op:'host', enabled:false}, description:m.memory_sync_stop_warning(), label:m.memory_sync_stop(), danger:true,
          })} />
        : <MachineRow title={m.memory_sync_enable()} action disabled={busy} onPress={() => send({op:'host', enabled:true})} />}
    </MachineGroup> : null}
  </>;
}

function Version({choice,children,disabled,onPress}: {choice:MemoryChoice;children:ReactNode;disabled:boolean;onPress:()=>void}) {
  return <>
    <PlainRow title={choice.title} description={memoryMetadata(choice)}/>
    {children}
    <MachineRow title={m.memory_sync_choose()} action disabled={disabled} onPress={onPress}/>
  </>;
}

function Connection({link, peers, busy, send}: {
  link: MemoryLink;
  peers: string[];
  busy: boolean;
  send: (command: SyncCommand) => void;
}) {
  const {peer, card, approved, relay} = link;
  const local = {peer, local_card:card};
  const routes = [null, ...peers.filter(machine => machine !== peer)];
  return <MachineGroup>
    <PlainRow title={peer} error={syncProblem(link.problem,link.blocked)}
      description={approved ? m.memory_sync_active() : m.memory_sync_waiting()} />
    {approved ? <>
      <MachineRow title={m.memory_sync_progress(link)} description={m.memory_sync_delivery(link)} />
      {relay ? <MachineHelp>{m.memory_sync_receipt()}</MachineHelp> : null}
      {!link.blocked ? <MachineRow title={m.memory_sync_retry()} description={m.memory_sync_retry_hint()} action disabled={busy} onPress={() => send({op:'retry', ...local})} /> : null}
      {routes.length > 1 || relay ? <PickerRow title={m.memory_sync_relay()} description={m.memory_sync_route()}
        disabled={busy} value={relay ?? m.memory_sync_direct()}
        options={routes.map((id,i) => ({ id:String(i), title:id ?? m.memory_sync_direct(), selected:id === relay }))}
        onPick={id => {
          const next = routes[Number(id)];
          if (next !== undefined && next !== relay) send({op:'relay', ...local, relay:next});
        }} /> : null}
    </> : null}
  </MachineGroup>;
}
