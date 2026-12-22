import type { ReactNode } from 'react';
import type { MemoryConfig } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { StateRow } from './pageParts';
import { useMemoryServer, type useMemoryPage } from './useMemoryPage';

/** Conteúdo que depende do ajuste lido: sem servidor, carregando ou com falha, a linha de estado no lugar. */
export function ConfigReady({ page, children }: { page: ReturnType<typeof useMemoryPage>; children: (config: MemoryConfig) => ReactNode }) {
  const server = useMemoryServer();
  if (!server) return <StateRow text={m.mobile_memory_no_server()} />;
  if (page.config.kind === 'ok') return <>{children(page.config.data)}</>;
  return page.config.kind === 'error' ? <StateRow error text={page.config.text} retryLabel={m.lista_tentar_novamente()} onRetry={() => void page.load()} />
    : <StateRow text={m.comum_carregando()} />;
}
