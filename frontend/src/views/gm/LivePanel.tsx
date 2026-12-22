import { useLayoutEffect, useRef } from 'react';
import { now, send } from '../../api/state';
import type { GamePhaseName, GmGame, GmPlayer, MeetingStage } from '../../api/types';
import { Button } from '../../components/Button';
import { Panel } from '../../components/Panel';
import { Pill } from '../../components/Pill';
import { useT } from '../../i18n';
import { remaining, useClock } from '../../play/time';
import GameSettingsPanel from './GameSettingsPanel';
import { canUndoKill, logLine, playerNote, playerState, stageSettled, startedAt } from './logic';
import { MovePhone } from './MoveTicket';
import { ConfirmButton } from './parts';
import PlayersPanel, { BadgeSelect, Kick, Who } from './PlayersPanel';
import './live.css';

const PHASE_KEY: Record<GamePhaseName, string> = {
  lobby: 'gm.phase_lobby',
  reveal: 'gm.phase_reveal',
  playing: 'gm.phase_playing',
  meeting: 'gm.phase_meeting',
  ended: 'gm.phase_ended',
};

const STAGE_KEY: Record<MeetingStage, string> = {
  gather: 'gm.stage_gather',
  discussion: 'gm.stage_discussion',
  voting: 'gm.stage_voting',
  results: 'gm.stage_results',
  vote_out: 'gm.stage_vote_out',
};

/** The LIVE GAME tab. In the lobby nobody has a role yet: then it holds the lobby's two sections. */
export default function LivePanel({ game }: { game: GmGame }) {
  const clock = useClock(now());
  const lobby = game.phase === 'lobby';
  return (
    <div className="gm-cols live-cols">
      <div className="gm-col">{lobby ? <PlayersPanel game={game} /> : <Round game={game} clock={clock} />}</div>
      <div className="gm-col">
        <Controls game={game} clock={clock} />
        {lobby ? <GameSettingsPanel game={game} /> : <Meeting game={game} clock={clock} />}
        <Log game={game} />
      </div>
    </div>
  );
}

/** The Setup header: only what everybody in the room knows, a guest may be looking. */
export function LobbyChips({ game }: { game: GmGame }) {
  const t = useT();
  return (
    <>
      <PhaseChip phase={game.phase} />
      <span className="gm-chip">{t('gm.players_count', { count: game.players.length })}</span>
    </>
  );
}

function isRunning(phase: GamePhaseName): boolean {
  return phase !== 'lobby' && phase !== 'ended';
}

function PhaseChip({ phase }: { phase: GamePhaseName }) {
  const t = useT();
  return (
    <span className="gm-chip">
      <span className={`gm-dot is-${isRunning(phase) ? 'ok' : 'warn'}`} />
      {t(PHASE_KEY[phase])}
    </span>
  );
}

/** The Live header. */
export function GameChips({ game }: { game: GmGame }) {
  const t = useT();
  const clock = useClock(now());
  const { phase } = game;
  const start = isRunning(phase) ? startedAt(game.log) : null;
  const alive = game.players.filter((p) => p.alive);
  if (phase === 'lobby') return <LobbyChips game={game} />;
  return (
    <>
      <PhaseChip phase={phase} />
      {/* The time since the start, so the two are the other way round. */}
      {start !== null && <span className="gm-chip is-mono">{remaining(start, clock)}</span>}
      {(phase === 'playing' || phase === 'meeting') && (
        <span className="gm-chip">
          <span className={`gm-dot is-${game.comms.sabotaged ? 'danger' : 'ok'}`} />
          {t(game.comms.sabotaged ? 'gm.comms_down' : 'gm.comms_ok')}
        </span>
      )}
      {game.winner && <span className="gm-chip">{t(game.winner === 'crew' ? 'gm.crew_won' : 'gm.saboteurs_won')}</span>}
      <span className="gm-chip">
        {t('gm.alive_count', { count: alive.length })} · {t('gm.saboteurs_count', { count: alive.filter((p) => p.role === 'saboteur').length })}
      </span>
    </>
  );
}

interface Timed {
  game: GmGame;
  clock: number;
}

function Round({ game, clock }: Timed) {
  const t = useT();
  return (
    <Panel title={t('gm.players')} subtitle={t('gm.players_secret')}>
      <div className="live-table">
        <div className="live-th" aria-hidden="true">
          <span>{t('gm.col_player')}</span>
          <span>{t('gm.col_role')}</span>
          <span>{t('gm.col_state')}</span>
          <span>{t('gm.col_badge')}</span>
          <span>{t('gm.phone')}</span>
        </div>
        <ul className="gm-list">
          {game.players.map((p) => (
            <PlayerRow key={p.player.id} game={game} player={p} clock={clock} />
          ))}
        </ul>
      </div>
    </Panel>
  );
}

function PlayerRow({ game, player: p, clock }: Timed & { player: GmPlayer }) {
  const t = useT();
  const state = playerState(p, clock);
  const note = playerNote(p, game.phase, clock);
  return (
    <li className={`live-row${p.alive || p.body ? '' : ' is-out'}`}>
      <Who player={p.player} dead={p.body} ghost={!p.alive} />
      <span className={`live-tag live-role is-${p.role ?? 'none'}`}>{p.role && t(p.role === 'saboteur' ? 'gm.role_saboteur' : 'gm.role_crew')}</span>
      <span className="live-state">
        <span className={`live-tag is-${state.tone}`}>{t(state.key, state.params)}</span>
        {note && <span className="live-note">{t(note.key, note.params)}</span>}
      </span>
      <BadgeSelect game={game} player={p} />
      <span className="live-phone">
        <span className={`gm-dot is-${p.connected ? 'ok' : 'neutral'}`} />
        <span className="live-phone-text">
          <span>
            <span className="sr-only">{t('gm.phone')}: </span>
            {t(p.connected ? 'gm.phone_on' : 'gm.phone_away')}
          </span>
          {p.push && <span>{t('gm.phone_push')}</span>}
        </span>
      </span>
      <span className="live-act">
        {p.cause !== 'kicked' && <Kick player={p.player} />}
        {p.cause !== 'kicked' && <MovePhone player={p.player} />}
        {/* Last, so that the other two stay where they are when it comes and goes. */}
        {canUndoKill(p, game) && (
          <ConfirmButton
            label={t('gm.undo_kill')}
            confirm={t('gm.undo_confirm')}
            about={p.player.name}
            onConfirm={() => send({ type: 'undo_kill', player_id: p.player.id })}
          />
        )}
      </span>
    </li>
  );
}

function SkipStage({ stage }: { stage: MeetingStage | undefined }) {
  const t = useT();
  const since = useRef(0);
  useLayoutEffect(() => {
    since.current = performance.now();
  }, [stage]);
  const skip = () => {
    if (stage && stageSettled(since.current, performance.now())) send({ type: 'meeting_advance', stage });
  };
  // The keys: a tap that armed the one must not count for the other.
  if (stage === 'voting') return <ConfirmButton key="voting" label={t('gm.skip_stage')} confirm={t('gm.skip_voting_confirm')} onConfirm={skip} />;
  return (
    <Button key="stage" tone="neutral" disabled={!stage} onClick={(e) => e.detail > 1 || skip()} onKeyDown={(e) => e.repeat && e.preventDefault()}>
      {t('gm.skip_stage')}
    </Button>
  );
}

function Controls({ game, clock }: Timed) {
  const t = useT();
  const { phase, comms, emergency_ready_at } = game;
  const playing = phase === 'playing';
  const over = phase === 'lobby' || phase === 'ended';
  const emergency = emergency_ready_at > clock ? t('gm.emergency_in', { time: remaining(clock, emergency_ready_at) }) : t('gm.emergency_ready');
  const sabotage = comms.ready_at > clock ? t('gm.sabotage_in', { time: remaining(clock, comms.ready_at) }) : t('gm.sabotage_ready');
  return (
    <Panel title={t('gm.controls')}>
      <div className="live-controls">
        <ConfirmButton
          className="live-red"
          label={t('gm.call_meeting')}
          confirm={t('gm.call_meeting_confirm')}
          disabled={!playing}
          onConfirm={() => send({ type: 'gm_call_meeting' })}
        />
        <Button tone="neutral" className="live-orange" disabled={!playing || comms.sabotaged} onClick={() => send({ type: 'gm_sabotage_comms' })}>
          {t('gm.sabotage_comms')}
        </Button>
        <SkipStage stage={game.meeting?.stage} />
        <Button tone="neutral" disabled={!comms.sabotaged} onClick={() => send({ type: 'clear_comms' })}>
          {t('gm.clear_comms')}
        </Button>
        <ConfirmButton
          label={t('gm.end_crew')}
          confirm={t('gm.end_crew_confirm')}
          disabled={over}
          onConfirm={() => send({ type: 'end_game', winner: 'crew' })}
        />
        <ConfirmButton
          label={t('gm.end_saboteurs')}
          confirm={t('gm.end_saboteurs_confirm')}
          disabled={over}
          onConfirm={() => send({ type: 'end_game', winner: 'saboteurs' })}
        />
        <ConfirmButton label={t('gm.new_lobby')} confirm={t('gm.new_lobby_confirm')} onConfirm={() => send({ type: 'new_lobby' })} />
      </div>
      <p className="gm-meta">
        {/* Outside a round the two times are old ones, and while comms are down neither can be used. */}
        {playing && !comms.sabotaged && `${emergency} · ${sabotage} · `}
        {t('gm.controls_note')}
      </p>
    </Panel>
  );
}

function Meeting({ game, clock }: Timed) {
  const t = useT();
  const m = game.meeting;
  if (!m) {
    return (
      <Panel title={t('gm.meeting')}>
        <p className="gm-text">{t('gm.meeting_none')}</p>
      </Panel>
    );
  }
  const nameOf = (id: string) => game.players.find((p) => p.player.id === id)?.player.name ?? '?';
  const who = { name: m.caller?.name ?? '?', body: m.body?.name ?? '?' };
  return (
    <Panel
      title={t('gm.meeting')}
      actions={
        <>
          <Pill tone="accent">{t(STAGE_KEY[m.stage])}</Pill>
          <span className="live-timer">{remaining(clock, m.ends_at)}</span>
        </>
      }
    >
      <p className="gm-text">{t(m.reason === 'gm' ? 'gm.meeting_by_gm' : m.reason === 'body' ? 'gm.meeting_by_body' : 'gm.meeting_by_button', who)}</p>
      {m.stage === 'voting' && (
        <p className="gm-text">{t('gm.votes_in', { votes: m.votes.length, players: game.players.filter((p) => p.alive).length })}</p>
      )}
      <ul className="live-lines">
        {m.votes.map((v) => (
          <li key={v.voter}>
            {v.target === null ? t('gm.log_vote_skip', { name: nameOf(v.voter) }) : t('gm.log_vote', { name: nameOf(v.voter), target: nameOf(v.target) })}
          </li>
        ))}
      </ul>
    </Panel>
  );
}

/** Newest first. The clock's time, not the game's: the start may have left the log. */
function Log({ game }: { game: GmGame }) {
  const t = useT();
  return (
    <Panel title={t('gm.log')}>
      {game.log.length === 0 ? (
        <p className="gm-empty">{t('gm.log_empty')}</p>
      ) : (
        <div className="live-log" role="region" aria-label={t('gm.log')} tabIndex={0}>
          <ul className="live-lines">
            {[...game.log].reverse().map((entry, i) => {
              const line = logLine(entry);
              return (
                <li key={i}>
                  <span className="live-at">{new Date(entry.at).toLocaleTimeString('en-GB')}</span>
                  <span>{t(line.key, line.params)}</span>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </Panel>
  );
}
