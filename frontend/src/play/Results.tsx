import type { MeetingPhase } from '../api/types';
import { CrewBot, OutlinedText } from '../components';
import { useT } from '../i18n';
import { paint, resultRows } from './meetingRules';

export default function Results({ phase }: { phase: MeetingPhase }) {
  const t = useT();
  const rows = resultRows(phase);
  const voted = rows.filter((row) => row.count > 0);
  return (
    <div className="meet-screen">
      <OutlinedText as="h1" className="meet-title meet-title--m">
        {t('meeting.results')}
      </OutlinedText>
      <ul role="list" className="meet-list meet-rows">
        {rows.map(({ player, count, voters, top }) => (
          <li key={player?.id ?? 'skip'} className={top ? 'meet-pcard is-top' : 'meet-pcard'}>
            {player && <CrewBot {...paint(player.color)} size={36} />}
            <span className="meet-name meet-row-name">{player ? player.name : t('meeting.skipped')}</span>
            <span className="meet-voters">
              {voters.map((voter) => (
                <CrewBot key={voter.id} {...paint(voter.color)} size={26} />
              ))}
              {/* The names too: a colour alone does not tell everybody who it is. */}
              {voters.length > 0 && <span className="meet-voter-names">{voters.map((voter) => voter.name).join(', ')}</span>}
            </span>
            <span className="meet-count">{count}</span>
          </li>
        ))}
      </ul>
      {voted.length > 0 && (
        <p className="meet-note meet-center">
          {t(voted.some((row) => row.voters.length > 0) ? 'meeting.results_named' : 'meeting.results_anonymous')}
        </p>
      )}
    </div>
  );
}
