import type { ReactNode } from 'react';
import { useServer } from '../api/state';
import type { MeetingPhase, MeetingReason, PlayerView } from '../api/types';
import { CrewBot, OutlinedText } from '../components';
import { useT } from '../i18n';
import { countdownKey, paint } from './meetingRules';
import Results from './Results';
import { remaining, useClock } from './time';
import Vote, { Who } from './Vote';
import VotedOut from './VotedOut';
import './meeting.css';

const CALLED: Record<MeetingReason, string> = {
  body: 'meeting.who_body',
  button: 'meeting.who_button',
  gm: 'meeting.who_gm',
};
const REPORT: Record<MeetingReason, string> = {
  body: 'meeting.report_body',
  button: 'meeting.report_button',
  gm: 'meeting.report_gm',
};

/** Who called the meeting, and whose body it is about. */
function names(phase: MeetingPhase) {
  return { caller: phase.caller?.name ?? '', body: phase.body?.name ?? '' };
}

function Gather({ phase, timer }: { phase: MeetingPhase; timer: ReactNode }) {
  const t = useT();
  const body = phase.reason === 'body';
  return (
    <div className="meet-screen meet-gather">
      <div className="meet-band">
        <div className="meet-band-in">
          <div className="meet-band-bots">
            {phase.caller && <CrewBot {...paint(phase.caller.color)} size={96} />}
            {phase.body && <CrewBot {...paint(phase.body.color)} size={96} dead />}
          </div>
          <OutlinedText as="h1" className="meet-band-title">
            <span>{t(body ? 'meeting.body_1' : 'meeting.called_1')}</span>{' '}
            <span>{t(body ? 'meeting.body_2' : 'meeting.called_2')}</span>
          </OutlinedText>
        </div>
      </div>
      <p className="meet-who">{t(CALLED[phase.reason], names(phase))}</p>
      <div className="meet-card meet-go">
        <h2 className="meet-h2">{t('meeting.go')}</h2>
        {timer}
      </div>
      <p className="meet-note meet-bottom">{t('meeting.gather_note')}</p>
    </div>
  );
}

function Discussion({ view, phase, timer }: { view: PlayerView; phase: MeetingPhase; timer: ReactNode }) {
  const t = useT();
  const { caller, body } = names(phase);
  return (
    <div className="meet-screen">
      <OutlinedText as="h1" className="meet-title meet-title--l">
        {t('meeting.discuss')}
      </OutlinedText>
      <div className="meet-countdown">{timer}</div>
      <ul role="list" aria-label={t('meeting.players')} className="meet-list meet-grid">
        {phase.players.map(({ player, alive }) => {
          const you = player.id === view.me.id;
          return (
            <li key={player.id} className={alive ? 'meet-pcard' : 'meet-pcard is-dead'}>
              <Who player={player} dead={!alive}>
                {you && <span className="meet-tag is-you">{t('meeting.you')}</span>}
                {!alive && <span className="meet-tag is-dead">{t('meeting.dead')}</span>}
                {alive && !you && <span className="meet-tag">{t('meeting.alive')}</span>}
              </Who>
            </li>
          );
        })}
      </ul>
      <div className="meet-card">
        <p className="meet-text">
          {t(REPORT[phase.reason])
            .split(/(\{\w+\})/)
            .map((part) => (part === '{caller}' ? <b key={part}>{caller}</b> : part === '{body}' ? <b key={part}>{body}</b> : part))}
        </p>
        <p className="meet-note">{t(view.me.alive ? 'meeting.talk' : 'meeting.dead_note')}</p>
      </div>
    </div>
  );
}

export default function Meeting({ view }: { view: PlayerView }) {
  const t = useT();
  const clock = useClock(useServer().now());
  const { phase } = view;
  if (phase.phase !== 'meeting') return null;

  const label = countdownKey(phase.stage);
  const timer = label && (
    <>
      <span className="meet-label">{t(label)}</span>
      <span role="timer" className="meet-timer">
        {remaining(clock, phase.ends_at)}
      </span>
    </>
  );
  switch (phase.stage) {
    case 'gather':
      return <Gather phase={phase} timer={timer} />;
    case 'discussion':
      return <Discussion view={view} phase={phase} timer={timer} />;
    case 'voting':
      return <Vote view={view} phase={phase} timer={timer} />;
    case 'results':
      return <Results phase={phase} />;
    case 'vote_out':
      return phase.result && <VotedOut result={phase.result} />;
  }
}
