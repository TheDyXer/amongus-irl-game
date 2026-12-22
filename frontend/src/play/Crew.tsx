import type { Me, PlayerView } from '../api/types';
import { CrewBot, OutlinedText, Pill } from '../components';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { commsVariant } from './round';
import ScanButton from './ScanButton';
import './round.css';

const WAVES = 'M21.3 31 A14 14 0 0 1 21.3 13 M42.7 13 A14 14 0 0 1 42.7 31 M15.2 36.1 A22 22 0 0 1 15.2 7.9 M48.8 7.9 A22 22 0 0 1 48.8 36.1';

export function RolePill({ role }: { role: Me['role'] }) {
  const t = useT();
  return role === 'saboteur' ? (
    <Pill tone="danger" className="round-role round-role--saboteur">
      {t('round.saboteur')}
    </Pill>
  ) : (
    <Pill tone="accent" className="round-role">
      {t('round.crew')}
    </Pill>
  );
}

/** The player's robot, name and role at the top of a living player's screen. */
export function Identity({ me }: { me: Me }) {
  return (
    <header className="round-who">
      <div className="round-float">
        <CrewBot color={COLORS[me.color].body} shadow={COLORS[me.color].shadow} size={56} />
      </div>
      <div className="round-who__text">
        <h1 className="round-name">{me.name}</h1>
        <RolePill role={me.role} />
      </div>
    </header>
  );
}

/** The COMMS SABOTAGED card in the player's variant; nothing while comms work. */
export function CommsAlert({ view }: { view: PlayerView }) {
  const t = useT();
  const variant = commsVariant(view);
  if (variant === null) return null;
  const crew = variant === 'crew';
  return (
    <section className="round-card round-card--alert" role="alert">
      <div className="round-alert__head">
        <OutlinedText as="h2" className={crew ? 'round-alert__title round-alert__title--crew' : 'round-alert__title'}>
          {t('round.comms_title')}
        </OutlinedText>
        {crew && (
          <svg viewBox="0 0 64 64" width={64} height={64} aria-hidden="true">
            <g fill="none" strokeLinecap="round">
              <path d={WAVES} stroke="#0b0e13" strokeWidth={8} />
              <path d={WAVES} stroke="#ffd400" strokeWidth={4} />
            </g>
            <path d="M22 60 L32 28 L42 60 Z" fill="#ffffff" stroke="#0b0e13" strokeWidth={4.5} strokeLinejoin="round" />
            <path d="M27.5 48 L36.5 48" fill="none" stroke="#0b0e13" strokeWidth={4} strokeLinecap="round" />
            <circle cx={32} cy={22} r={6} fill="#ff3b30" stroke="#0b0e13" strokeWidth={4} />
          </svg>
        )}
      </div>
      <p className="round-text">
        {crew ? (
          <>
            {t('round.comms_crew')} <b>{t('round.comms_crew_where')}</b>
          </>
        ) : variant === 'saboteur' ? (
          t('round.comms_saboteur')
        ) : (
          t('round.comms_ghost')
        )}
      </p>
    </section>
  );
}

export default function Crew({ view }: { view: PlayerView }) {
  const t = useT();
  const { me, phase } = view;
  if (phase.phase !== 'playing') return null;
  return (
    <div className="round-screen">
      <div className="round-body">
        <Identity me={me} />
        <CommsAlert view={view} />
        {!phase.comms_down && (
          <section className="round-card">
            <h2 className="round-h2">{t('round.your_tasks')}</h2>
            <p className="round-small">{t('round.no_tasks')}</p>
          </section>
        )}
        {me.badge !== null && (
          <section className="round-card">
            <h2 className="round-h2">{t('round.badge', { number: String(me.badge).padStart(2, '0') })}</h2>
            <p className="round-small">{t('round.badge_hint')}</p>
          </section>
        )}
      </div>
      <div className="round-scanbar">
        <ScanButton />
      </div>
    </div>
  );
}
