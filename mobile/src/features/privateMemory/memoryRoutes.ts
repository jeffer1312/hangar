/** As abas da Memória e as telas que elas empilham. */
export const MEMORY_ROUTES = {
  notes: '/config/memoria', dream: '/config/memoria/sonho', projects: '/config/memoria/projetos', spend: '/config/memoria/gasto',
  settings: '/config/memoria/ajustes', writer: '/config/memoria-writer', search: '/config/memoria-search', machines: '/config/memoria-machines',
  how: '/config/memoria-how', habits: '/config/memoria-habits', folders: '/config/memoria-folders', outside: '/config/memoria-outside',
} as const;

/** Aba, e não tela empilhada sobre elas: Notas e o que mora embaixo da rota dela. */
export const isTab = (path: string) => path === MEMORY_ROUTES.notes || path.startsWith(`${MEMORY_ROUTES.notes}/`);
