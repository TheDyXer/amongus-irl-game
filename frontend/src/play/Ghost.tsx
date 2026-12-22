import type { PlayerView } from '../api/types';
import { CrewBot, OutlinedText } from '../components';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { CommsAlert, RolePill } from './Crew';
import { staysDown } from './round';
import { SabotageTile } from './Saboteur';
import './round.css';

/** No SCAN button: the server answers every scan of a dead player with nothing until tasks exist (Phase 3). */
export default function Ghost({ view }: { view: PlayerView }) {
  const t = useT();
  const { me, phase } = view;
  if (phase.phase !== 'playing') return null;
  const { saboteur, comms_down: commsDown } = phase;
  return (
    <div className="round-screen">
      <div className={commsDown ? 'round-body round-ghost round-ghost--comms' : 'round-body round-ghost'}>
        <div className="round-ghost__robot">
          <CrewBot color={COLORS[me.color].body} shadow={COLORS[me.color].shadow} size={commsDown ? 96 : 150} ghost />
        </div>
        <OutlinedText as="h1" className="round-ghost__title">
          {t('round.dead')}
        </OutlinedText>
        <div className="round-ghost__who">
          <span className="round-pname">{me.name}</span>
          <RolePill role={me.role} />
        </div>
        <CommsAlert view={view} />
        <section className="round-card">
          {staysDown(view) ? (
            <>
              <p className="round-text">
                <b>{t('round.ghost_stay')}</b>
              </p>
              <p className="round-text">{t('round.ghost_after')}</p>
            </>
          ) : (
            <p className="round-text">{t('round.ghost_quiet')}</p>
          )}
        </section>
        {saboteur !== null ? (
          <SabotageTile info={saboteur} commsDown={commsDown} />
        ) : (
          !commsDown && (
            <section className="round-card">
              <h2 className="round-h2">{t('round.your_tasks')}</h2>
              <p className="round-small">{t('round.no_tasks')}</p>
            </section>
          )
        )}
      </div>
    </div>
  );
}
