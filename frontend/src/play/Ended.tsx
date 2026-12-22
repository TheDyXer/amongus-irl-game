import type { PlayerView, Winner } from '../api/types';
import { CrewBot, OutlinedText } from '../components';
import { WIN_REASON } from '../game/winReason';
import { useT } from '../i18n';
import { paint } from './meetingRules';
import './meeting.css';

const WINNER: Record<Winner, string> = {
  crew: 'meeting.crew_wins',
  saboteurs: 'meeting.saboteurs_win',
};

export default function Ended({ view }: { view: PlayerView }) {
  const t = useT();
  const { phase } = view;
  if (phase.phase !== 'ended') return null;
  return (
    <div className="meet-screen meet-ended" data-testid={phase.won ? 'victory' : 'defeat'}>
      <OutlinedText as="h1" className={phase.won ? 'meet-verdict' : 'meet-verdict is-lost'}>
        {t(phase.won ? 'meeting.victory' : 'meeting.defeat')}
      </OutlinedText>
      <p className="meet-label meet-ended-why">
        {t(WINNER[phase.winner])} · {t(WIN_REASON[phase.reason])}
      </p>
      <section className="meet-card meet-roles">
        <h2 className="meet-h2">{t('meeting.who_was_what')}</h2>
        <ul role="list" className="meet-grid">
          {phase.roles.map(({ player, role }) => (
            <li key={player.id} className="meet-role">
              <CrewBot {...paint(player.color)} size={26} />
              <span className="meet-whois">
                <span className="meet-name">{player.name}</span>
                <span className={role === 'saboteur' ? 'meet-tag is-saboteur' : 'meet-tag is-you'}>
                  {t(role === 'saboteur' ? 'meeting.saboteur' : 'meeting.crew')}
                </span>
              </span>
            </li>
          ))}
        </ul>
      </section>
      <p className="meet-note meet-bottom">{t('meeting.waiting')}</p>
    </div>
  );
}
