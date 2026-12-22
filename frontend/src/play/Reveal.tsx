import type { Color, PlayerView, RevealPhase } from '../api/types';
import { useServer } from '../api/state';
import { CrewBot, OutlinedText } from '../components';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { Countdown } from './Countdown';
import { revealStage } from './round';
import { remaining, useClock } from './time';
import './round.css';

function Hush() {
  const t = useT();
  return (
    <div className="round-hush">
      <div className="round-hush__art" aria-hidden="true">
        <svg className="round-radar" viewBox="-100 -100 200 200">
          <g fill="none" stroke="#1f2a5e" strokeWidth={1.2}>
            <circle r={97} />
            <circle r={72} />
            <circle r={47} />
            <path d="M-97 0 H97 M0 -97 V97" />
          </g>
        </svg>
        <svg className="round-radar round-radar--sweep" viewBox="-100 -100 200 200">
          <path d="M0 0 L97 0 A97 97 0 0 0 84 -48.5 Z" fill="#2b3a8a" opacity={0.75} />
        </svg>
        <div className="round-hush__robot round-pop">
          <CrewBot color={COLORS.red.body} shadow={COLORS.red.shadow} size={190} />
        </div>
        <svg className="round-hush__mute round-pop" viewBox="0 0 64 64">
          <circle cx={32} cy={32} r={28} fill="#ffffff" stroke="#0b0e13" strokeWidth={5} />
          <path d="M15 27 H23 L33 18 V46 L23 37 H15 Z" fill="#0b0e13" />
          <path d="M40 26 L51 38 M51 26 L40 38" fill="none" stroke="#ff4d6d" strokeWidth={5.5} strokeLinecap="round" />
        </svg>
      </div>
      <OutlinedText as="h1" className="round-hush__title round-pop">
        {t('round.hush')}
      </OutlinedText>
      <p className="round-label round-hush__hint">{t('round.hush_hint')}</p>
    </div>
  );
}

/** Places on the 358 × 290 stage for the four robots around a crew member. */
const OTHERS = [
  [6, 96],
  [58, 44],
  [224, 44],
  [276, 96],
];
const OTHER_COLORS: Color[] = ['red', 'yellow', 'pink', 'lime', 'teal'];

function CrewStage({ color }: { color: Color }) {
  // Any four other colours: they stand for the group, not for real players.
  const others = OTHER_COLORS.filter((c) => c !== color);
  return (
    <svg className="round-stage" viewBox="0 0 358 290" aria-hidden="true">
      <ellipse cx={179} cy={230} rx={170} ry={52} fill="#18205a" />
      {OTHERS.map(([x, y], i) => (
        <g key={x} transform={`translate(${x} ${y})`} opacity={0.55}>
          <CrewBot color={COLORS[others[i]].body} shadow={COLORS[others[i]].shadow} size={76} />
        </g>
      ))}
      <g transform="translate(104 62)">
        <CrewBot color={COLORS[color].body} shadow={COLORS[color].shadow} size={150} />
      </g>
    </svg>
  );
}

function SaboteurStage({ view, phase }: { view: PlayerView; phase: RevealPhase }) {
  const t = useT();
  const team = [{ ...view.me, name: t('round.you') }, ...phase.teammates];
  const size = team.length > 2 ? 110 : 150;
  const step = size + 14;
  return (
    <div className="round-stage">
      <svg viewBox="0 0 358 290" aria-hidden="true">
        <ellipse cx={179} cy={230} rx={170} ry={52} fill="#3a1029" />
        {team.map((p, i) => (
          <g key={p.id} transform={`translate(${179 + (i - (team.length - 1) / 2) * step - size / 2} ${236 - size * 1.24})`}>
            <CrewBot color={COLORS[p.color].body} shadow={COLORS[p.color].shadow} size={size} />
          </g>
        ))}
      </svg>
      <div className="round-stage__names">
        {team.map((p, i) => (
          <span key={p.id} className={i === 0 ? 'round-pname' : 'round-pname round-red'} style={{ width: `${(step / 358) * 100}%` }}>
            {p.name}
          </span>
        ))}
      </div>
    </div>
  );
}

export default function Reveal({ view }: { view: PlayerView }) {
  const t = useT();
  const now = useClock(useServer().now());
  const { me, phase } = view;
  if (phase.phase !== 'reveal') return null;
  if (revealStage(now, phase.ends_at) === 'hush') return <Hush />;
  const saboteur = me.role === 'saboteur';
  const mates = phase.teammates;
  return (
    <div className={saboteur ? 'round-reveal round-reveal--saboteur' : 'round-reveal'}>
      <span className="round-label">{t('round.your_role')}</span>
      <OutlinedText as="h1" className="round-reveal__role round-pop">
        {saboteur ? t('round.saboteur') : t('round.crew')}
      </OutlinedText>
      {saboteur ? (
        <p className="round-reveal__line">
          {mates.length === 0 ? (
            t('round.reveal_alone')
          ) : (
            <>
              {t('round.reveal_mates', { count: mates.length })} <b className="round-red">{mates.map((p) => p.name).join(', ')}</b>
            </>
          )}
        </p>
      ) : (
        <p className="round-reveal__line">
          <b className="round-red">{t('round.reveal_count', { count: phase.saboteur_count })}</b>{' '}
          {t('round.reveal_hiding', { count: phase.saboteur_count })}
        </p>
      )}
      {saboteur ? <SaboteurStage view={view} phase={phase} /> : <CrewStage color={me.color} />}
      <div className={saboteur ? 'round-card round-card--red' : 'round-card'}>
        {saboteur ? (
          <>
            <p className="round-text">
              <b>{t('round.tip_kill')}</b> {t('round.tip_kill_body')}
            </p>
            <p className="round-text">
              <b>{t('round.tip_comms')}</b> {t('round.tip_comms_body')}
            </p>
          </>
        ) : (
          <>
            <p className="round-text">
              <b>{t('round.tip_tasks')}</b> {t('round.tip_tasks_body')}
            </p>
            <p className="round-text">
              <b>{t('round.tip_body')}</b> {t('round.tip_body_body')}
            </p>
            <p className="round-text">
              <b>{t('round.tip_vote')}</b> {t('round.tip_vote_body')}
            </p>
          </>
        )}
      </div>
      <div className="round-reveal__start">
        <Countdown label={t('round.starts_in')} left={remaining(now, phase.ends_at)} />
      </div>
    </div>
  );
}
