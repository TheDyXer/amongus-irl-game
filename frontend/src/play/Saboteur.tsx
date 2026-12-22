import { useState } from 'react';
import type { PlayerView, SaboteurInfo, View } from '../api/types';
import { useServer } from '../api/state';
import { Button, CrewBot, Pill } from '../components';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { Countdown } from './Countdown';
import { CommsAlert, Identity } from './Crew';
import { killTile, sabotageTile } from './round';
import ScanButton from './ScanButton';
import { useClock } from './time';
import './round.css';

/** Only tells whether a kill is possible: the kill itself is a scan. */
function KillTile({ info }: { info: SaboteurInfo }) {
  const t = useT();
  const tile = killTile(info, useClock(useServer().now()));
  if (tile === null) return null;
  if (tile.state === 'cooling') {
    return (
      <div className="round-tile round-tile--cooling">
        <Countdown label={t('round.next_kill')} left={tile.left} />
        <span className="round-small">{t('round.next_kill_hint')}</span>
      </div>
    );
  }
  return (
    <div className="round-tile round-tile--kill">
      <svg viewBox="0 0 48 48" width={40} height={40} aria-hidden="true">
        <g transform="translate(3 -1) rotate(40 24 24)" fill="#ffffff" stroke="#0b0e13" strokeWidth={3}>
          <path d="M19 29 L19 7 Q19 3 21.5 3 Q29 8 29 17 L29 29 Z" strokeLinejoin="round" />
          <rect x={19} y={33.5} width={10} height={12} rx={3} />
          <rect x={15.5} y={28.5} width={17} height={5} rx={2} />
          <circle cx={24} cy={37.5} r={1.4} fill="#0b0e13" stroke="none" />
          <circle cx={24} cy={41.5} r={1.4} fill="#0b0e13" stroke="none" />
        </g>
      </svg>
      <span className="round-tile__title">{t('round.kill_ready')}</span>
      <span className="round-small">{t('round.kill_ready_hint')}</span>
    </div>
  );
}

/** The SABOTAGE COMMS button, or what runs instead of it. A dead saboteur has it too. */
export function SabotageTile({ info, commsDown }: { info: SaboteurInfo; commsDown: boolean }) {
  const t = useT();
  const { view, now, connected, send, lastError } = useServer();
  // Waits for the answer, a new view or a refusal: a second tap would be refused right after a success.
  const [sent, setSent] = useState<{ id: string; view: View | null } | null>(null);
  const waiting = sent !== null && sent.view === view && lastError?.ref !== sent.id;
  const tile = sabotageTile(info, commsDown, useClock(now()));
  if (tile.state === 'running') {
    return (
      <div className="round-tile round-tile--running">
        <span className="round-label">{t('round.sabotage_running')}</span>
        <span className="round-down">{t('monitor.comms_down')}</span>
        <span className="round-small">{t('round.sabotage_running_hint')}</span>
      </div>
    );
  }
  return (
    <Button
      tone="neutral"
      className="round-tile round-tile--sabotage"
      disabled={!connected || waiting || tile.state !== 'ready'}
      onClick={() => {
        const id = send({ type: 'sabotage_comms' });
        if (id !== null) setSent({ id, view });
      }}
    >
      <svg viewBox="0 0 48 48" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth={3.5} strokeLinecap="round">
        <path d="M16 44 L24 21 L32 44 M19.5 34 H28.5" strokeLinejoin="round" />
        <circle cx={24} cy={16} r={4} fill="currentColor" stroke="none" />
        <path d="M18.3 10.3 A8 8 0 0 0 18.3 21.7 M29.7 10.3 A8 8 0 0 1 29.7 21.7 M14.1 6.1 A14 14 0 0 0 14.1 25.9 M33.9 6.1 A14 14 0 0 1 33.9 25.9" />
      </svg>
      <span>{t('round.sabotage')}</span>
      <span className="round-tile__state">
        {tile.state === 'ready' ? t('round.sabotage_ready') : t('round.sabotage_ready_in', { time: tile.left })}
      </span>
    </Button>
  );
}

export default function Saboteur({ view }: { view: PlayerView }) {
  const t = useT();
  const { me, phase } = view;
  if (phase.phase !== 'playing' || phase.saboteur === null) return null;
  const { saboteur, comms_down: commsDown } = phase;
  const mates = saboteur.teammates;
  return (
    <div className="round-screen">
      <div className="round-body">
        <Identity me={me} />
        {!commsDown && mates.length > 0 && (
          <div className="round-mates">
            {mates.map((p) => (
              <CrewBot key={p.id} color={COLORS[p.color].body} shadow={COLORS[p.color].shadow} size={26} />
            ))}
            <p className="round-text">
              <b>
                {t('round.mates', { count: mates.length })} <span className="round-red">{mates.map((p) => p.name).join(', ')}</span>
              </b>
            </p>
          </div>
        )}
        <div className="round-tiles">
          <KillTile info={saboteur} />
          <SabotageTile info={saboteur} commsDown={commsDown} />
        </div>
        <CommsAlert view={view} />
        {commsDown ? (
          <section className="round-card">
            <h2 className="round-h2">{t('round.fake_hidden')}</h2>
            <p className="round-small">{t('round.fake_hidden_hint')}</p>
          </section>
        ) : (
          <section className="round-card">
            <div className="round-card__head">
              <h2 className="round-h2">{t('round.fake_tasks')}</h2>
              <Pill tone="neutral" className="round-never">
                {t('round.never_count')}
              </Pill>
            </div>
            <p className="round-small">{t('round.no_tasks')}</p>
          </section>
        )}
      </div>
      <div className="round-scanbar">
        <ScanButton />
      </div>
    </div>
  );
}
