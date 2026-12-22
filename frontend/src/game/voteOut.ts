import type { VoteOut } from '../api/types';

/**
 * The first line of a vote's outcome. When `params` has a `count` (saboteurs left, sent only with
 * `reveal_role`), the second line is `t('game.saboteurs_left', params)`.
 */
export function voteOutKey(result: VoteOut): { key: string; params: Record<string, string | number> } {
  const { voted_out, role, saboteurs_left, tie } = result;
  const left: Record<string, number> = saboteurs_left === null ? {} : { count: saboteurs_left };
  if (!voted_out) return { key: tie ? 'game.vote_out_tie' : 'game.vote_out_skipped', params: left };
  const params = { name: voted_out.name, ...left };
  if (role === null) return { key: 'game.vote_out_hidden', params };
  return { key: role === 'saboteur' ? 'game.vote_out_saboteur' : 'game.vote_out_crew', params };
}
