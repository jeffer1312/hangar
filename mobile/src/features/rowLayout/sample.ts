import { pieceHasData, ROW_PIECES, type AggSession } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

/** Sessão de exemplo da prévia (sem nenhuma aberta) e da animação da novidade. */
export function sampleRowSession(color: string): AggSession {
  const now = Date.now() / 1000;
  return {
    serverId: 'row-layout-sample', serverLabel: m.news_rows_sample_machine(), serverColor: color,
    name: m.news_rows_sample_session(), state: 'working', provider: 'claude', tracked: true,
    label: m.news_rows_sample_summary(), cwd: `/${m.news_rows_sample_folder()}`, branch: m.news_rows_sample_branch(), repo: m.news_rows_sample_folder(),
    last_activity: now - 30, model: 'claude-opus-5-5', status_line: '🤖 Opus 5.5 (high)', git_ahead: 1, git_added: 12, git_removed: 3, plan_total: 6, plan_done: 2,
  };
}

/** A sessão aberta com mais peças com dado: é ela que a prévia mostra. */
export function richestSession(rows: readonly AggSession[], multi: boolean, children: (s: AggSession) => number): AggSession | null {
  let best: AggSession | null = null;
  let score = -1;
  for (const row of rows) {
    if (row.state === 'dead') continue;
    const ctx = { multi, children: children(row) };
    const n = ROW_PIECES.filter((p) => pieceHasData(p, row, ctx)).length;
    if (n > score) { best = row; score = n; }
  }
  return best;
}
