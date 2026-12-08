import { useEffect, useState } from 'react';
import {
  ORG_MEMBERS_RETRY_MS, orgMembersCached, orgMembersKnown, subscribeOrgMembers, type OrgMember, type PairPerson, type Server,
} from '@hangar/core';
import { useServers } from '../../stores/servers';
import { OrgPhoto } from '../company/OrgPhoto';

/** O membro da empresa da pessoa: a última lista lida na hora, trocada pela atual quando a guardada venceu e pela que
 *  a tela Empresa ler depois; null sem lista. */
function useOrgMember(server: Server | null, slug: string, account: string): OrgMember | null {
  const find = (list: OrgMember[] | null) => list?.find((x) => x.account === account) ?? null;
  const [member, setMember] = useState(() => (server ? find(orgMembersKnown(server, slug)) : null));
  const serverId = server?.id;
  useEffect(() => {
    setMember(find(server ? orgMembersKnown(server, slug) : null));
    if (!server) return;
    let alive = true;
    let retry: ReturnType<typeof setTimeout> | undefined;
    const read = () => {
      retry = undefined;
      void orgMembersCached(server, slug).then((list) => {
        if (!alive) return;
        setMember(find(list));
        // Sem lista a busca falhou; antes do prazo da falha guardada a nova leitura nem iria à rede.
        if (list === null) retry = setTimeout(read, ORG_MEMBERS_RETRY_MS);
      });
    };
    read();
    const stop = subscribeOrgMembers(server, slug, (list) => {
      clearTimeout(retry);
      retry = undefined;
      setMember(find(list));
    });
    return () => {
      alive = false;
      clearTimeout(retry);
      stop();
    };
    // A lista é guardada pelo id do servidor: o objeto novo do mesmo servidor não busca de novo.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [serverId, slug, account]);
  return member;
}

/** Foto da pessoa do par, pela máquina da sessão: miniatura, endereço do perfil ou iniciais, como na tela Empresa. */
export function PairPersonPhoto({ serverId, person, size }: { serverId: string; person: PairPerson; size: number }) {
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  const member = useOrgMember(server, person.org_slug, person.account);
  return (
    <OrgPhoto server={server} slug={person.org_slug} account={person.account} displayName={person.display_name}
      avatarUrl={member?.avatar_url} avatarVersion={member?.avatar_version} size={size} />
  );
}
