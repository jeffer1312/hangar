import { useEffect, useRef, useState } from 'react';
import { handoffAccount, providerName, transferConversation, type AgentAccount, type AgentPending, type PickerRow, type Provider, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import type { AccountSession } from '../../chat/sessionAccountOptions';
import { recordOpenCodeModel } from '../../stores/openCodePicker';
import { toast } from '../../ui/Toast';
import { modelEfforts } from './pills';

/** Levar a conversa para um modelo de outro agente: a escolha espera a confirmação, e o servidor troca quando o turno acaba. */
export function useModelHandoff({ server, session, accounts, failed, onDone }: {
  server: Server | null; session: AccountSession | null; accounts: readonly AgentAccount[]; failed?: readonly AgentPending[]; onDone: () => void;
}) {
  const [pending, setPending] = useState<PickerRow | null>(null);
  const [chosenEffort, setEffort] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const source = JSON.stringify([server?.id, server?.baseUrl, server?.token, session?.name, session?.lifecycle_id, session?.jsonl]);
  const latest = useRef(source);
  latest.current = source;
  // Sem os dados da vida: a troca muda a conversa antes de a resposta chegar.
  const scope = JSON.stringify([server?.id, session?.name]);
  const latestScope = useRef<string | null>(scope);
  latestScope.current = scope;
  useEffect(() => () => { latestScope.current = null; }, []);
  // Outra conversa no lugar: a escolha e o erro eram da anterior.
  useEffect(() => { setPending(null); setError(null); setBusy(false); }, [source]);

  const account = pending ? handoffAccount(accounts, pending.agent, pending.id, failed) : null;
  const model = pending && account?.models.find((it) => it.id === pending.id);
  // A lista vazia não vem na resposta: se outro modelo da conta traz níveis, o que não traz é modelo sem eles.
  const silent = !account?.models.some((it) => it.efforts?.length);
  const levels = !pending || !model ? [] : modelEfforts(pending.agent, [silent ? model : { ...model, efforts: model.efforts ?? [] }], model.id);

  // A conta de destino pode mudar entre uma leitura e outra, e com ela os níveis.
  const effort = levels.includes(chosenEffort) ? chosenEffort : '';

  // Uma escolha nova depois do pedido vale mais que a resposta dele.
  const attempt = useRef(0);
  const choose = (row: PickerRow | null) => { if (busy) return; attempt.current++; setPending(row); setEffort(''); setError(null); };
  const start = async () => {
    if (busy || !pending || !account?.credential || !server || !session?.lifecycle_id) return;
    const asked = source;
    const askedScope = scope;
    const mine = ++attempt.current;
    setBusy(true); setError(null);
    try {
      const result = await transferConversation(session.name, { credential_id: account.credential, source_life: session.lifecycle_id,
        source_jsonl: session.jsonl ?? '', model: pending.id, effort: effort || null, when_idle: true }, server);
      const accepted = 'pending' in result && result.pending ? !!result.handoff
        : result.ok && result.conta === account.credential && result.provider === pending.agent && !!result.transfer_id;
      if (!accepted) throw new Error(m.native_invalid_response());
      recordOpenCodeModel(pending.agent, pending.id);
      toast.ok(result.ok ? pending.agent === 'opencode' ? m.mobile_session_switch_agent_success({ agent: account.label }) : m.mobile_session_account_success({ conta: account.label }) : m.handoff_waiting_agent({ agent: providerName(pending.agent as Provider) }));
      if (latestScope.current !== askedScope || attempt.current !== mine) return;
      setPending(null);
      onDone();
    } catch (e) {
      const message = e instanceof Error ? e.message : m.native_invalid_response();
      if (latestScope.current !== null && latest.current === asked && attempt.current === mine) setError(message); else toast.erro(message);
    } finally {
      if (latest.current === asked) setBusy(false);
    }
  };
  return { pending, account, levels, effort, setEffort, busy, error, choose, start };
}
