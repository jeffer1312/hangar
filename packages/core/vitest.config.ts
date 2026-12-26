import { defineConfig } from 'vitest/config';

// Fora do UTC do CI, esquecer a conversão para o horário local reprova o teste.
process.env.TZ = 'America/Sao_Paulo';
export default defineConfig({
  test: {
    // Um fork por núcleo (o padrão do vitest) com mais de uma suíte rodando ao mesmo tempo
    // enche a RAM e joga a máquina em swap. Dois bastam pro tamanho desta suíte.
    maxWorkers: 2,
    environment: 'node',
    include: ['src/**/*.test.ts'],
    globals: true,
    // As mensagens compiladas (20 MB) vão direto pelo Node: reescritas pelo vitest, custavam segundos a cada arquivo de teste.
    server: { deps: { external: [/\/core\/src\/paraglide\//] } },
    // A transformação de cada módulo fica em disco entre rodadas.
    experimental: { fsModuleCache: true },
  },
});
