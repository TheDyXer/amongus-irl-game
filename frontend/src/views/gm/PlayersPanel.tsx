import { memo, useId } from 'react';
import { send } from '../../api/state';
import type { GmGame, GmPlayer, PublicPlayer } from '../../api/types';
import { Button } from '../../components/Button';
import { CrewBot } from '../../components/CrewBot';
import { Panel } from '../../components/Panel';
import { useT } from '../../i18n';
import { COLORS } from '../../theme/colors';
import { badgeIsTaken, changesClosedSelect, startProblem } from './logic';
import { MovePhone } from './MoveTicket';
import { ConfirmButton } from './parts';
import './live.css';

/** PLAYERS & BADGES: the join code, who is in, which badge they wear, and the start. */
export default function PlayersPanel({ game }: { game: GmGame }) {
  const t = useT();
  return (
    <Panel title={t('gm.players_badges')}>
      <div className="gm-row">
        <div className="gm-row-main">
          <span className="gm-label">{t('gm.join_code')}</span>
          <span className="live-code">{game.join_code}</span>
        </div>
        <Button tone="neutral" onClick={() => send({ type: 'rotate_join_code' })}>
          {t('gm.new_code')}
        </Button>
      </div>
      {game.players.length === 0 ? (
        <p className="gm-empty">{t('gm.players_empty')}</p>
      ) : (
        <div className="live-table">
          <div className="live-th is-lobby" aria-hidden="true">
            <span>{t('gm.col_player')}</span>
            <span>{t('gm.col_badge')}</span>
            <span>{t('gm.col_code')}</span>
          </div>
          <ul className="gm-list">
            {game.players.map((p) => (
              <li key={p.player.id} className="live-row is-lobby">
                <Who player={p.player} />
                <BadgeSelect game={game} player={p} />
                <span className="live-short">
                  <span className="sr-only">{t('gm.col_code')} </span>
                  {p.short_code}
                </span>
                <span className="live-act">
                  {p.cause !== 'kicked' && (
                    <>
                      <Kick player={p.player} />
                      <MovePhone player={p.player} />
                    </>
                  )}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}
      <StartButton game={game} />
    </Panel>
  );
}

export function Who({ player, dead, ghost }: { player: PublicPlayer; dead?: boolean; ghost?: boolean }) {
  const color = COLORS[player.color];
  return (
    <span className="live-who">
      <CrewBot color={color.body} shadow={color.shadow} size={26} dead={dead} ghost={ghost} />
      <span className="live-name">{player.name}</span>
    </span>
  );
}

export function Kick({ player }: { player: PublicPlayer }) {
  const t = useT();
  return (
    <ConfirmButton
      label={t('gm.kick')}
      confirm={t('gm.kick_confirm')}
      about={player.name}
      onConfirm={() => send({ type: 'kick_player', player_id: player.id })}
    />
  );
}

/** Links a badge or none. In the lobby also one that somebody else has: the server takes it from them.
 * memo: the live table renders 4 times a second, and that must not touch an open list. */
export const BadgeSelect = memo(function BadgeSelect({ game, player: p }: { game: GmGame; player: GmPlayer }) {
  const t = useT();
  const label = (number: number, holder: string | null) => {
    const text = String(number).padStart(2, '0');
    const other = holder === p.player.id ? undefined : game.players.find((q) => q.player.id === holder);
    return other ? `${text} · ${other.player.name}` : text;
  };
  return (
    <select
      className={`gm-field live-badge${p.badge === null ? ' is-missing' : ''}`}
      aria-label={t('gm.badge_of', { name: p.player.name })}
      value={p.badge ?? ''}
      disabled={p.cause === 'kicked'}
      onKeyDown={(e) => changesClosedSelect(e) && e.preventDefault()} // each step would take somebody's badge
      onChange={(e) => send({ type: 'link_badge', player_id: p.player.id, badge: e.target.value ? Number(e.target.value) : null })}
    >
      <option value="">--</option>
      {game.badges.map((b) => (
        <option key={b.number} value={b.number} disabled={badgeIsTaken(game, b.player_id, p.player.id)}>
          {label(b.number, b.player_id)}
        </option>
      ))}
    </select>
  );
});

function StartButton({ game }: { game: GmGame }) {
  const t = useT();
  const id = useId();
  const problem = startProblem(game);
  return (
    <div className="live-start">
      <p id={id} className="live-problem" role="status">
        {problem && t(problem)}
      </p>
      <Button tone="ok" size="l" disabled={problem !== null} aria-describedby={id} onClick={() => send({ type: 'start_game' })}>
        {t('gm.start_game')}
      </Button>
    </div>
  );
}
