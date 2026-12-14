import { useCallback, useEffect, useRef, useState } from 'react';
import { RefreshControl } from 'react-native';
import { Stack, useLocalSearchParams } from 'expo-router';
import { listApiKeys, type ApiKeyEntry, type ApiKeysSnapshot } from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { MachineGroup, MachineHelp, MachineRow } from '../../src/features/machines/MachineRows';
import { Notice } from '../../src/features/machines/parts';
import { ApiKeySheet } from '../../src/features/apiKeys/ApiKeySheet';
import { entrySubtitle, featureLabel } from '../../src/features/apiKeys/labels';
import { useServers } from '../../src/stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';

const errMsg = (e: unknown) => (e instanceof Error && e.message ? e.message : m.api_keys_error_load());

export default function ApiKeysScreen() {
  const { serverId } = useLocalSearchParams<{ serverId?: string }>();
  const server = useServers((s) =>
    serverId ? s.servers.find((item) => item.id === serverId) ?? null : s.active(),
  );
  const [snapshot, setSnapshot] = useState<ApiKeysSnapshot | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const [editing, setEditing] = useState<{ entry: ApiKeyEntry | null; openedGen: number } | null>(null);
  const seq = useRef(0);
  const serverGen = useRef(0);
  const serverRef = useRef(server);
  serverRef.current = server;

  const load = useCallback(() => {
    const current = serverRef.current;
    if (!current) {
      setLoading(false);
      setError('');
      return;
    }
    const id = ++seq.current;
    setLoading(true);
    setError('');
    listApiKeys(current)
      .then((next) => {
        if (id === seq.current) setSnapshot(next);
      })
      .catch((e: unknown) => {
        if (id === seq.current) setError(errMsg(e));
      })
      .finally(() => {
        if (id === seq.current) setLoading(false);
      });
  }, []);

  useEffect(() => {
    serverGen.current++;
    setSnapshot(null);
    setEditing(null);
    load();
    return () => {
      seq.current++;
    };
  }, [load, server?.id, server?.baseUrl, server?.token]);

  return (
    <Pagina
      refreshControl={<RefreshControl refreshing={loading} onRefresh={load} />}
    >
      <Stack.Screen options={{ title: m.api_keys_title() }} />
      <MachineHelp>{m.api_keys_subtitle()}</MachineHelp>
      {!server ? <InfoNotice text={m.native_settings_offline()} /> : null}
      {server && error ? (
        <>
          <Notice text={error} error />
          <MachineGroup>
            <MachineRow
              title={m.lista_tentar_novamente()}
              action
              disabled={loading}
              onPress={load}
            />
          </MachineGroup>
        </>
      ) : null}
      {server && !snapshot && loading ? <InfoNotice text={m.comum_carregando()} /> : null}
      {server && snapshot ? (
        <>
          <MachineGroup>
            <MachineRow
              title={m.api_keys_new()}
              action
              onPress={() => setEditing({ entry: null, openedGen: serverGen.current })}
            />
          </MachineGroup>
          {snapshot.keys.length ? (
            <MachineGroup>
              {snapshot.keys.map((entry) => {
                const uses = entry.usages.length
                  ? entry.usages.map(featureLabel).join(', ')
                  : m.api_keys_unused();
                return (
                  <MachineRow
                    key={entry.id}
                    title={entry.name}
                    description={`${entrySubtitle(entry)}\n${uses}`}
                    onPress={() => setEditing({ entry, openedGen: serverGen.current })}
                  />
                );
              })}
            </MachineGroup>
          ) : (
            <InfoNotice text={m.api_keys_empty_hint()} />
          )}
          <MachineHelp>{m.api_keys_migration_hint()}</MachineHelp>
        </>
      ) : null}
      {server && editing ? (
        <ApiKeySheet
          key={`${editing.openedGen}:${editing.entry?.id ?? 'new'}`}
          server={server}
          entry={editing.entry}
          existing={snapshot?.keys ?? []}
          onClose={() =>
            setEditing((cur) => (cur?.openedGen === editing.openedGen ? null : cur))
          }
          onChanged={(next) => {
            if (editing.openedGen !== serverGen.current) return;
            seq.current++;
            setLoading(false);
            setError('');
            setSnapshot(next);
          }}
        />
      ) : null}
    </Pagina>
  );
}
