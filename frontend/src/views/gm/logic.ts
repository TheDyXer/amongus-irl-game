import type {
  CamSlot,
  GameLogEntry,
  GamePhaseName,
  GameSettings,
  GameSettingsPatch,
  GmGame,
  GmPlayer,
  MoveTicketEvent,
  PendingPairing,
  PublicPlayer,
} from '../../api/types';
import type { PillTone } from '../../components/Pill';

/** Status pill of a camera slot, from the relay link and the frame signal. */
export function camStatus(c: CamSlot): { key: string; tone: PillTone } {
  if (c.link === 'idle') return { key: 'gm.cam_empty', tone: 'neutral' };
  if (c.link === 'disabled') return { key: 'gm.cam_off', tone: 'neutral' };
  if (c.link === 'busy') return { key: 'gm.cam_busy', tone: 'danger' };
  if (c.signal === 'live') return { key: 'gm.cam_live', tone: 'ok' };
  if (c.signal === 'lost') return { key: 'monitor.signal_lost', tone: 'warn' };
  if (c.link === 'connecting') return { key: 'gm.cam_connecting', tone: 'accent' };
  if (c.link === 'backoff') return { key: 'gm.cam_retrying', tone: 'warn' };
  return { key: 'gm.cam_no_signal', tone: 'danger' };
}

export function torchKey(c: CamSlot): { key: string; tone: PillTone } {
  if (c.torch_state === 'unknown') return { key: 'gm.torch_state_unknown', tone: 'warn' };
  switch (c.torch) {
    case 'ready':
      return { key: 'gm.torch_ready', tone: 'ok' };
    case 'pro_required':
      return { key: 'gm.torch_pro', tone: 'warn' };
    case 'unsupported':
      return { key: 'gm.torch_unsupported', tone: 'neutral' };
    default:
      return { key: 'gm.torch_checking', tone: 'neutral' };
  }
}

/** Oldest request first, ties broken by code, so rows never jump while the GM reads them. */
export function sortPending(pending: readonly PendingPairing[]): PendingPairing[] {
  return [...pending].sort((a, b) => a.created_at - b.created_at || a.code.localeCompare(b.code));
}

/** i18n key of a server code: err.* lives in the errors namespace, gm.notice.* / gm.toast.* in gm. */
export function codeKey(code: string): string {
  return code.startsWith('err.') ? `errors.${code.slice(4)}` : code;
}

/** "m:ss" for countdowns; never negative. */
export function mmss(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** Translation key and count for "n s/min/h ago". */
export function ago(ms: number): { key: string; n: number } {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 5) return { key: 'gm.ago_now', n: 0 };
  if (s < 60) return { key: 'gm.ago_s', n: s };
  if (s < 3600) return { key: 'gm.ago_min', n: Math.floor(s / 60) };
  if (s < 172_800) return { key: 'gm.ago_h', n: Math.floor(s / 3600) };
  return { key: 'gm.ago_d', n: Math.floor(s / 86_400) };
}

const OCTET = '(25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)';
const IPV4 = new RegExp(`^${OCTET}(\\.${OCTET}){3}$`);
export const DROIDCAM_PORT = 4747;

/** "192.168.1.73" or "192.168.1.73:4747" → host and port; null when malformed. */
export function parseHostPort(input: string): { host: string; port: number } | null {
  const [host, port, ...rest] = input.trim().split(':');
  if (rest.length || !IPV4.test(host)) return null;
  if (port === undefined) return { host, port: DROIDCAM_PORT };
  const n = /^\d{1,5}$/.test(port) ? Number(port) : 0;
  return n >= 1 && n <= 65535 ? { host, port: n } : null;
}

export const PIN_RE = /^[0-9]{6,8}$/;
/** i18n key of what is wrong with a new PIN typed twice, or null. */
export function newPinProblem(pin: string, again: string): string | null {
  if (!PIN_RE.test(pin)) return 'gm.pin_rule';
  return pin === again ? null : 'gm.pin_mismatch';
}

const TOKEN_ALPHABET = 'ACDEFHJKLMNPQRTUVWXY';
const TOKEN_RE = new RegExp(`^[${TOKEN_ALPHABET}]{8}$`);

/** Upper-cases the setup token and drops spaces and dashes people copy along with it. */
export function normalizeToken(input: string): string {
  return input.toUpperCase().replace(/[\s-]/g, '');
}

export function validToken(token: string): boolean {
  return TOKEN_RE.test(token);
}

/** Digits only, at most 8. */
export function pinInput(input: string): string {
  return input.replace(/\D/g, '').slice(0, 8);
}

// ------------------------------------------------------------------ the game

export type NumberSetting = { [K in keyof GameSettings]: GameSettings[K] extends number ? K : never }[keyof GameSettings];

/** docs/CONTRACT-PHASE2.md §1; the longest kill delay is also never below the shortest. */
export const SETTING_RANGES: Record<NumberSetting, readonly [number, number]> = {
  saboteurs: [0, 3],
  kill_cooldown_s: [10, 120],
  kill_delay_min_s: [0, 60],
  kill_delay_max_s: [0, 90],
  emergency_meetings: [0, 3],
  emergency_cooldown_s: [0, 120],
  gather_s: [0, 120],
  discussion_s: [0, 300],
  voting_s: [15, 300],
  sabotage_cooldown_s: [10, 180],
  tasks_per_player: [0, 8],
};

export function clampSettings(form: GameSettings): GameSettings {
  const out = { ...form };
  for (const key of Object.keys(SETTING_RANGES) as NumberSetting[]) {
    const [min, max] = SETTING_RANGES[key];
    out[key] = Math.min(max, Math.max(min, out[key]));
  }
  out.kill_delay_max_s = Math.max(out.kill_delay_min_s, out.kill_delay_max_s);
  return out;
}

/** The changed fields of `form`, each inside its range. */
export function settingsPatch(current: GameSettings, form: GameSettings): GameSettingsPatch {
  const changed = Object.entries(clampSettings(form)).filter(([key, value]) => value !== current[key as keyof GameSettings]);
  return Object.fromEntries(changed) as GameSettingsPatch;
}

/** What a tap sends: compared with what the GM sees, which is `draft` over the server's `current`. */
export function tapSettings(current: GameSettings, draft: GameSettingsPatch | null, tapped: Partial<GameSettings>): GameSettingsPatch {
  const seen = { ...current, ...draft } as GameSettings;
  return settingsPatch(seen, { ...seen, ...tapped });
}

/** Whether this key would change a closed `<select>` at once: the arrows and their relatives, and a
 * typed character. Space, Enter and Alt+Down only open the list. */
export function changesClosedSelect(e: { key: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean }): boolean {
  if (e.altKey || e.ctrlKey || e.metaKey) return false;
  return /^(Arrow|Page)|^(Home|End)$/.test(e.key) || (e.key.length === 1 && e.key !== ' ');
}

/** i18n key of why the game can't start now, or null. */
export function startProblem({ phase, start_problems }: Pick<GmGame, 'phase' | 'start_problems'>): string | null {
  if (phase !== 'lobby') return 'errors.not_in_lobby';
  return start_problems.length > 0 ? codeKey(start_problems[0]) : null;
}

/** Whether another player wears this badge, so that the game master has to free it first. In the lobby a badge may
 * still change hands at once. A kicked player's is free: nobody can take it off them, and it does nothing any more. */
export function badgeIsTaken({ phase, players }: Pick<GmGame, 'phase' | 'players'>, holder: string | null, wearer: string): boolean {
  if (phase === 'lobby' || holder === wearer) return false;
  return players.some((p) => p.player.id === holder && p.cause !== 'kicked');
}

/** For this long after a new stage has begun, a tap on SKIP STAGE was meant for the one before. */
const STAGE_GUARD_MS = 1000;

export function stageSettled(since: number, now: number): boolean {
  return now - since >= STAGE_GUARD_MS;
}

const LOG_KEYS: Record<string, string> = {
  joined: 'gm.log_joined',
  left: 'gm.log_left',
  kill: 'gm.log_kill',
  death: 'gm.log_death',
  report: 'gm.log_report',
  voted_out: 'gm.log_voted_out',
  fixed: 'gm.log_fixed',
  kicked: 'gm.log_kicked',
  undo: 'gm.log_undo',
  reopened: 'gm.log_reopened',
  moved: 'gm.log_moved',
  relinked: 'gm.log_relinked',
};

function logKey({ code, params }: GameLogEntry): string {
  const name = code.replace(/^game\.log\./, '');
  switch (name) {
    case 'started':
      return params.saboteurs === '1' ? 'gm.log_started_one_saboteur' : 'gm.log_started';
    case 'meeting':
      if (params.reason === 'body') return 'gm.log_meeting_body';
      return params.reason === 'button' ? 'gm.log_meeting_button' : 'gm.log_meeting_gm';
    // An empty name is the GM, an empty target a vote for skip.
    case 'sabotage':
      return params.name ? 'gm.log_sabotage' : 'gm.log_sabotage_gm';
    case 'vote':
      return params.target ? 'gm.log_vote' : 'gm.log_vote_skip';
    case 'ended':
      return params.winner === 'crew' ? 'gm.log_ended_crew' : 'gm.log_ended_saboteurs';
    default:
      return LOG_KEYS[name] ?? code;
  }
}

/** The text of a log entry; an unknown code is shown as it is. */
export function logLine(entry: GameLogEntry): { key: string; params: Record<string, string> } {
  return { key: logKey(entry), params: entry.params };
}

/** When the last game started, or null when that entry has left the log (it holds 100). */
export function startedAt(log: readonly GameLogEntry[]): number | null {
  return log.filter((entry) => entry.code.endsWith('.started')).at(-1)?.at ?? null;
}

interface Line {
  key: string;
  params?: Record<string, string | number>;
}

export function playerState(p: GmPlayer, now: number): Line & { tone: 'ok' | 'warn' | 'danger' | 'neutral' } {
  if (p.dying_at !== null) return { key: 'gm.state_dying', params: { time: mmss(p.dying_at - now) }, tone: 'warn' };
  if (p.alive) return { key: 'gm.state_alive', tone: 'ok' };
  if (p.body) return { key: 'gm.state_body', tone: 'danger' };
  return { key: p.cause === 'kicked' ? 'gm.state_kicked' : 'gm.state_ghost', tone: 'neutral' };
}

/** The small line under a player's state. */
export function playerNote(p: GmPlayer, phase: GamePhaseName, now: number): Line | null {
  if (p.cause === 'killed') return { key: 'gm.cause_killed' };
  if (p.cause === 'voted_out') return { key: 'gm.cause_voted_out' };
  if (p.cause === 'kicked' || p.role === null || phase === 'ended') return null;
  // Outside a round the time is an old one.
  if (phase === 'playing' && p.kill_ready_at !== null) {
    const left = p.kill_ready_at - now;
    return left > 0 ? { key: 'gm.kill_in', params: { time: mmss(left) } } : { key: 'gm.kill_ready' };
  }
  return { key: 'gm.meetings_left', params: { count: p.meetings_left } };
}

/** Whether UNDO KILL would be accepted. After the end only when kills decided the round. */
export function canUndoKill(p: GmPlayer, { phase, reason }: Pick<GmGame, 'phase' | 'reason'>): boolean {
  if (phase === 'ended') return reason === 'kills' && p.cause === 'killed';
  return p.dying_at !== null || p.cause === 'killed';
}

/** Whose move ticket is still good, or null: it ends with its time and with the player. */
export function movingPlayer(ticket: Pick<MoveTicketEvent, 'player_id' | 'expires_at'>, players: readonly GmPlayer[], now: number): PublicPlayer | null {
  const holder = players.find((p) => p.player.id === ticket.player_id && p.cause !== 'kicked');
  return holder && now < ticket.expires_at ? holder.player : null;
}

/** docs/CONTRACT-PHASE2.md §8.4 */
const TICKET_MS = 300_000;

/** The countdown of a move ticket; never above its life, although `useNow` runs up to 1 s behind. */
export function moveTimeLeft(expiresAt: number, now: number): string {
  return mmss(Math.min(TICKET_MS, expiresAt - now));
}

/** Whether a player has moved since the log was `before`. */
export function hasMoved(name: string, before: readonly GameLogEntry[], log: readonly GameLogEntry[]): boolean {
  const newest = Math.max(0, ...before.map((entry) => entry.at));
  return log.some((entry) => entry.at > newest && entry.code.endsWith('.moved') && entry.params.name === name);
}
