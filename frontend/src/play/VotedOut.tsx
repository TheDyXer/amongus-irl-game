import type { VoteOut } from '../api/types';
import { CrewBot } from '../components';
import { voteOutKey } from '../game/voteOut';
import { useT } from '../i18n';
import { paint } from './meetingRules';

export default function VotedOut({ result }: { result: VoteOut }) {
  const t = useT();
  const { key, params } = voteOutKey(result);
  return (
    <div className="meet-screen meet-out">
      <div className="meet-platform">
        <svg viewBox="0 0 300 250" aria-hidden="true" className="meet-platform-base">
          <ellipse cx={150} cy={204} rx={132} ry={36} fill="#18205a" stroke="#ffd400" strokeWidth={4} strokeDasharray="14 10" />
        </svg>
        {result.voted_out && (
          <>
            <CrewBot {...paint(result.voted_out.color)} size={150} />
            <span className="meet-stamp">{t('meeting.voted_out')}</span>
          </>
        )}
      </div>
      <h1 className="meet-out-line">{t(key, params)}</h1>
      {'count' in params && <p className="meet-out-left">{t('game.saboteurs_left', params)}</p>}
    </div>
  );
}
