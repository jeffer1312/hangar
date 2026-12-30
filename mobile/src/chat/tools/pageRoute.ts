import type { HtmlPageRef } from '@hangar/core';

export const sessionHref = (serverId: string, sessionName: string) => `/s/${encodeURIComponent(serverId)}/${encodeURIComponent(sessionName)}`;

// Tela cheia da página: só o que a tela precisa para buscar o documento e mostrar o título.
export function pageScreenHref(serverId: string, sessionName: string, page: HtmlPageRef): string {
  const q = new URLSearchParams({ id: page.id, title: page.title });
  if (page.ownTheme) q.set('own', '1');
  if (page.presentation) q.set('deck', page.presentation.key);
  // Segmentos codificados: nome com `/`, `?` ou `#` quebraria a rota; o expo-router entrega os parâmetros já decodificados.
  return `${sessionHref(serverId, sessionName)}/page?${q.toString()}`;
}

// Parâmetro de rota do expo-router: repetido vira lista, e vale o primeiro.
export const one = (v: string | string[] | undefined) => (Array.isArray(v) ? v[0] : v) ?? '';

// Porta da rota do túnel: o número vem de link, então só inteiro de 1 a 65535.
export function portFromParam(v: string | string[] | undefined): number | null {
  const n = Number(one(v));
  return Number.isInteger(n) && n > 0 && n < 65536 ? n : null;
}

// Caminho do site aberto pelo túnel: vem de link, então só um caminho da própria porta, sem espaço nem controle.
export function tunnelPathFromParam(v: string | string[] | undefined): string {
  const path = one(v);
  return path.startsWith('/') && !/[\s\\\u0000-\u001f\u007f]/.test(path) ? path : '/';
}

// Tela do túnel de portas; o caminho só vai quando não é a raiz.
export function portTunnelHref(serverId: string, sessionName: string, port: number, path = '/'): string {
  const q = new URLSearchParams({ port: String(port) });
  if (path !== '/') q.set('path', path);
  return `${sessionHref(serverId, sessionName)}/port?${q.toString()}`;
}

export function pageFromParams(p: { id?: string | string[]; title?: string | string[]; own?: string | string[]; deck?: string | string[] }): HtmlPageRef | null {
  const id = one(p.id);
  if (!id) return null;
  const key = one(p.deck);
  return { id, title: one(p.title) || id, height: null, heights: {}, ownTheme: one(p.own) === '1', ...(key ? { presentation: { key, scenes: 0 } } : {}) };
}
