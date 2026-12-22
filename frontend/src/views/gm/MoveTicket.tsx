import { useEffect, useId, useState } from 'react';
import { send, useNow, useServerEvent } from '../../api/state';
import type { GameLogEntry, GmGame, MoveTicketEvent, PublicPlayer } from '../../api/types';
import { Button } from '../../components/Button';
import { Layer } from '../../components/Layer';
import { Qr } from '../../components/Qr';
import { useT } from '../../i18n';
import { hasMoved, moveTimeLeft, movingPlayer } from './logic';
import './live.css';

/** Asks for a ticket; `MoveTicket` shows it. No second tap: nothing changes until a phone uses it. */
export function MovePhone({ player }: { player: PublicPlayer }) {
  const t = useT();
  return (
    <Button
      tone="neutral"
      aria-label={`${t('gm.move_phone')}: ${player.name}`}
      onClick={() => send({ type: 'move_player', player_id: player.id })}
    >
      {t('gm.move_phone')}
    </Button>
  );
}

/** The QR code that moves a player to the phone that scans it. The ticket is a secret: it stays in this state only. */
export default function MoveTicket({ game }: { game: GmGame }) {
  const t = useT();
  const id = useId();
  const now = useNow();
  const [ticket, setTicket] = useState<(MoveTicketEvent & { log: GameLogEntry[] }) | null>(null); // with the log as it was then
  useServerEvent((e) => {
    if (e.type === 'move_ticket') setTicket({ ...e, log: game.log });
  });

  const player = ticket && movingPlayer(ticket, game.players, now);
  const over = ticket !== null && (player === null || hasMoved(player.name, ticket.log, game.log));
  useEffect(() => {
    if (over) setTicket(null);
  }, [over]);

  if (!ticket || !player || over) return null;
  const { name } = player;
  return (
    <Layer className="live-move" aria-labelledby={id} onClose={() => setTicket(null)}>
      <h2 id={id}>{t('gm.move_title', { name })}</h2>
      <Qr text={ticket.url} label={t('gm.move_qr', { name })} />
      <p className="gm-text">{t('gm.move_text')}</p>
      <p>
        <span className="gm-label">{t('gm.move_valid')}</span>{' '}
        <span role="timer" className="live-timer">
          {moveTimeLeft(ticket.expires_at, now)}
        </span>
      </p>
      <Button tone="neutral" onClick={() => setTicket(null)}>
        {t('common.close')}
      </Button>
    </Layer>
  );
}
