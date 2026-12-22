import type { CSSProperties } from 'react';
import type { EndedOverlay, MeetingCalledOverlay, PublicPlayer, ScreenView, VoteOut } from '../api/types';
import { CrewBot, OutlinedText } from '../components';
import { cx } from '../components/cx';
import { voteOutKey } from '../game/voteOut';
import { WIN_REASON } from '../game/winReason';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { calledLine, podium, saboteurs, sceneOf, winners } from './screens';
import './screens.css';

/** Its size comes from the CSS of `className`. */
function Bot({ player, dead, className }: { player: PublicPlayer; dead?: boolean; className: string }) {
  const { body, shadow } = COLORS[player.color];
  return (
    <span className={cx('tv-bot', className)}>
      <CrewBot color={body} shadow={shadow} dead={dead} />
    </span>
  );
}

function Hush() {
  const t = useT();
  return (
    <div className="tv__stage">
      <svg className="tv-hush__radar" viewBox="-100 -100 200 200" aria-hidden="true">
        <g fill="none" stroke="#1f2a5e" strokeWidth={0.8}>
          <circle r={97} />
          <circle r={72} />
          <circle r={47} />
          <path d="M-97 0 H97 M0 -97 V97" />
        </g>
      </svg>
      <svg className="tv-hush__radar tv-hush__radar--beam" viewBox="-100 -100 200 200" aria-hidden="true">
        <path d="M0 0 L97 0 A97 97 0 0 0 84 -48.5 Z" fill="#2b3a8a" opacity={0.75} />
      </svg>
      <span className="tv-bot tv-hush__bot tv-pop">
        <CrewBot color={COLORS.red.body} shadow={COLORS.red.shadow} />
      </span>
      <svg className="tv-hush__mute tv-pop" viewBox="0 0 64 64" aria-hidden="true">
        <circle cx={32} cy={32} r={28} fill="#ffffff" stroke="#0b0e13" strokeWidth={5} />
        <path d="M15 27 H23 L33 18 V46 L23 37 H15 Z" fill="#0b0e13" />
        <path d="M40 26 L51 38 M51 26 L40 38" fill="none" stroke="#FF4D6D" strokeWidth={5.5} strokeLinecap="round" />
      </svg>
      <OutlinedText as="h1" className="tv-hush__title tv-pop">{t('tv.hush')}</OutlinedText>
    </div>
  );
}

function Called({ overlay }: { overlay: MeetingCalledOverlay }) {
  const t = useT();
  const { reason, caller, body } = overlay;
  const line = calledLine(overlay);
  return (
    <div className="tv-band">
      <div className="tv-band__inner">
        {caller && <Bot player={caller} className={reason === 'body' ? 'tv-band__finder' : 'tv-band__caller'} />}
        {reason !== 'body' && (
          <svg className="tv-band__button" viewBox="0 0 200 124" aria-hidden="true">
            <g stroke="#0b0e13" strokeWidth={7}>
              <rect x={10} y={80} width={180} height={36} rx={10} fill="#4e5a6c" />
              <rect x={48} y={46} width={104} height={44} rx={8} fill="#b81818" />
              <ellipse cx={100} cy={48} rx={52} ry={16} fill="#ff4747" />
              <ellipse cx={96} cy={30} rx={24} ry={15} fill="#ffffff" strokeWidth={6} />
            </g>
          </svg>
        )}
        {body && <Bot player={body} dead className="tv-band__body" />}
        <div className="tv-band__text tv-pop">
          <OutlinedText as="h1" className="tv-band__title">
            {t(reason === 'body' ? 'tv.body_found' : 'tv.meeting_called')}
          </OutlinedText>
          {line && <p className="tv-band__line">{t(line.key, line.params)}</p>}
        </div>
      </div>
    </div>
  );
}

function VotedOut({ result }: { result: VoteOut }) {
  const t = useT();
  const { key, params } = voteOutKey(result);
  return (
    <div className="tv__stage">
      <svg className="tv-out__spot" viewBox="0 0 390 98" aria-hidden="true">
        <ellipse cx={195} cy={49} rx={190} ry={44} fill="#18205a" stroke="#ffd400" strokeWidth={5} strokeDasharray="18 12" />
      </svg>
      {result.voted_out && (
        <>
          <Bot player={result.voted_out} className="tv-out__bot" />
          <div className="tv-out__stamp">
            <span className="tv-pop">{t('tv.voted_out')}</span>
          </div>
        </>
      )}
      <p className="tv-out__who tv-late">{t(key, params)}</p>
      {'count' in params && <p className="tv-out__left tv-late tv-late--2">{t('game.saboteurs_left', params)}</p>}
    </div>
  );
}

function Ended({ overlay }: { overlay: EndedOverlay }) {
  const t = useT();
  const stage = winners(overlay);
  const names = saboteurs(overlay).map(({ name }) => name);
  return (
    <div className="tv__stage">
      <div className="tv-win__floor" />
      <div className="tv-win__head tv-rise">
        <OutlinedText as="h1" className="tv-win__title">
          {t(overlay.winner === 'crew' ? 'tv.crew_wins' : 'tv.saboteurs_win')}
        </OutlinedText>
      </div>
      <div className="tv-win__sub">
        <p className="tv-win__why">{t(WIN_REASON[overlay.reason])}</p>
        <p>{t('tv.saboteurs_were', { count: names.length, names: names.join(', ') })}</p>
      </div>
      <ul className="tv-win__crew">
        {stage.map((player, i) => {
          const { width, lift } = podium(i, stage.length);
          return (
            <li key={player.id} className="tv-win__one" style={{ '--w': width, '--lift': lift } as CSSProperties}>
              <Bot player={player} className="tv-win__bot" />
              <span className="tv-name">{player.name}</span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

/** The splash over the cameras of the Security station and the Spectator wall, while the server asks for one. */
export default function Overlay({ view }: { view: ScreenView }) {
  const { body, device } = view;
  const overlay = 'game' in body ? body.game.overlay : null;
  if (!overlay || overlay.kind === 'lobby') return null;
  const scene = sceneOf(body);
  // The key starts the animations again when one splash follows another.
  return (
    <section key={scene} className={cx('tv', `tv--${scene}`, device.low_motion && 'tv--still')} role="alert">
      {overlay.kind === 'hush' && <Hush />}
      {overlay.kind === 'meeting_called' && <Called overlay={overlay} />}
      {overlay.kind === 'vote_out' && <VotedOut result={overlay.result} />}
      {overlay.kind === 'ended' && <Ended overlay={overlay} />}
    </section>
  );
}
