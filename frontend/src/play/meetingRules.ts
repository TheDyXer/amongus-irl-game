import type { Color, MeetingPhase, MeetingStage, PublicPlayer } from '../api/types';
import { COLORS } from '../theme/colors';

/** The colour props of `CrewBot`. */
export function paint(color: Color): { color: string; shadow: string } {
  return { color: COLORS[color].body, shadow: COLORS[color].shadow };
}

/** The text before the countdown; the last two stages show none. */
export function countdownKey(stage: MeetingStage): string | null {
  switch (stage) {
    case 'gather':
      return 'meeting.discussion_in';
    case 'discussion':
      return 'meeting.voting_in';
    case 'voting':
      return 'meeting.voting_ends';
    default:
      return null;
  }
}

/** Whether this phone may still vote. A vote is final; a skip is a vote without a target. */
export function voteOpen(phase: MeetingPhase): boolean {
  return phase.can_vote && phase.my_vote === null;
}

export function voteHintKey(phase: MeetingPhase): string {
  if (phase.my_vote) return 'meeting.hint_locked';
  return phase.can_vote ? 'meeting.hint_tap' : 'meeting.dead_note';
}

/** The accessible name of a player's card; it must hold the text that the card shows, so also the YOU tag. */
export function voteForKey(own: boolean): string {
  return own ? 'meeting.vote_for_you' : 'meeting.vote_for';
}

/** The line for a voter whose vote a kick has taken away, or null. */
export function voteAgainKey(phase: MeetingPhase): string | null {
  return phase.vote_again ? 'meeting.vote_again' : null;
}

export interface ResultRow {
  /** null: the row of the skipped votes. */
  player: PublicPlayer | null;
  count: number;
  /** Empty when the votes are anonymous. */
  voters: PublicPlayer[];
  /** No other row has more votes. */
  top: boolean;
}

/** Most votes first, skip last. The dead are left out, unless they died after getting votes. */
export function resultRows(phase: MeetingPhase): ResultRow[] {
  const most = Math.max(phase.skip_count, ...phase.players.map((p) => p.vote_count));
  const row = (player: PublicPlayer | null, count: number, voters: PublicPlayer[]): ResultRow => ({
    player,
    count,
    voters,
    top: count > 0 && count === most,
  });
  return [
    ...phase.players
      .filter((p) => p.alive || p.vote_count > 0)
      .sort((a, b) => b.vote_count - a.vote_count)
      .map((p) => row(p.player, p.vote_count, p.voters)),
    row(null, phase.skip_count, phase.skip_voters),
  ];
}
