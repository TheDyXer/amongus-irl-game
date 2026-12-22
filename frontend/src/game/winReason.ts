import type { WinReason } from '../api/types';

/** Why a round ended, for the phones and the TV. */
export const WIN_REASON: Record<WinReason, string> = {
  votes: 'meeting.reason_votes',
  kills: 'meeting.reason_kills',
  tasks: 'meeting.reason_tasks',
  gm: 'meeting.reason_gm',
};
