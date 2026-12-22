import { useEffect, useEffectEvent, useId, type ReactNode } from 'react';
import { useServer } from '../api/state';
import type { ScanOutcome, ScanResultEvent } from '../api/types';
import { Button, CrewBot, Layer, OutlinedText } from '../components';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { resultTexts } from './scan';
import { remaining, useClock } from './time';
import './scan.css';

const CLOSE_MS = 4000;
const INK = '#0b0e13';

const CROSS = (
  <g fill="none" strokeLinecap="round">
    <path d="M13 13 L35 35 M35 13 L13 35" stroke={INK} strokeWidth={13} />
    <path d="M13 13 L35 35 M35 13 L13 35" stroke="#fff" strokeWidth={7} />
  </g>
);

/** The pictures of design/mockups/PhoneScan, in a 48 × 48 box. */
const ICONS: Record<ScanOutcome, ReactNode> = {
  kill: (
    <g transform="translate(3 -1) rotate(40 24 24)" fill="#fff" stroke={INK} strokeWidth={3}>
      <path d="M19 29 L19 7 Q19 3 21.5 3 Q29 8 29 17 L29 29 Z" strokeLinejoin="round" />
      <rect x={19} y={33.5} width={10} height={12} rx={3} />
      <rect x={15.5} y={28.5} width={17} height={5} rx={2} />
    </g>
  ),
  kill_cooldown: (
    <g fill="#fff" stroke={INK} strokeWidth={4} strokeLinecap="round" strokeLinejoin="round">
      <circle cx={24} cy={24} r={17} />
      <path d="M24 13 V24 L32 29" fill="none" />
    </g>
  ),
  teammate: CROSS,
  nothing: (
    <g fill="none" strokeLinecap="round">
      <path d="M12 24 H36" stroke={INK} strokeWidth={12} />
      <path d="M12 24 H36" stroke="#fff" strokeWidth={6} />
    </g>
  ),
  report: (
    <g transform="scale(2)" fill="#fff" stroke={INK} strokeWidth={1.4} strokeLinejoin="round">
      <path d="M8 16.5 L9.5 21 L12.2 21 L11.2 17.6 Z" />
      <path d="M2.5 10 Q2.5 8.8 3.7 8.8 L6.5 8.8 L6.5 15.2 L3.7 15.2 Q2.5 15.2 2.5 14 Z" />
      <path d="M6.5 8.8 L15 4.2 L15 19.8 L6.5 15.2 Z" />
      <path d="M18 9 Q20.5 12 18 15 M20.5 6.2 Q24 12 20.5 17.8" stroke="#fff" strokeWidth={2} strokeLinecap="round" fill="none" />
    </g>
  ),
  linked: (
    <g fill="none" strokeLinecap="round" strokeLinejoin="round">
      <path d="M10 25 L20 35 L38 13" stroke={INK} strokeWidth={13} />
      <path d="M10 25 L20 35 L38 13" stroke="#fff" strokeWidth={7} />
    </g>
  ),
  badge_taken: CROSS,
};

/** The answer to a scan, over the whole screen; it closes on a tap and by itself. */
export default function ScanResult({ event, onClose }: { event: ScanResultEvent; onClose: () => void }) {
  const t = useT();
  const id = useId();
  const { view, now } = useServer();
  const clock = useClock(now());
  const close = useEffectEvent(onClose);
  useEffect(() => {
    const timer = setTimeout(close, CLOSE_MS);
    return () => clearTimeout(timer);
  }, [event]);

  const { outcome, player } = event;
  // The `kill` event has no time in it; the view that comes before it has.
  const saboteur = view?.kind === 'player' && view.phase.phase === 'playing' ? view.phase.saboteur : null;
  const killReadyAt = event.ready_at ?? saboteur?.kill_ready_at ?? null;
  const { title, text, params } = resultTexts(event);
  const stillReady = outcome === 'teammate' && killReadyAt !== null && killReadyAt <= clock;

  return (
    <Layer
      className={`scan-layer scan-result scan-result--${outcome}`}
      onClose={onClose}
      onClick={onClose}
      aria-labelledby={id}
      aria-describedby={`${id}-text`}
    >
      <div className="scan-result__disc">
        <svg viewBox="0 0 48 48" aria-hidden="true">
          {ICONS[outcome]}
        </svg>
      </div>
      <h2 id={id} className="scan-result__heading">
        <OutlinedText font="title" className="scan-result__title">
          {t(title, params)}
        </OutlinedText>
      </h2>
      {player && (
        <div className="scan-result__player">
          <CrewBot color={COLORS[player.color].body} shadow={COLORS[player.color].shadow} size={56} dead={outcome === 'report'} />
          <div className="scan-result__who">
            <span className="scan-result__name">{player.name}</span>
            {outcome === 'teammate' && <span className="scan-result__role">{t('scan.saboteur')}</span>}
          </div>
        </div>
      )}
      <p id={`${id}-text`} className="scan-text scan-result__text">
        {t(text, params)} {stillReady && t('scan.teammate_ready')}
      </p>
      {(outcome === 'kill' || outcome === 'kill_cooldown') && killReadyAt !== null && (
        <div className="scan-result__timer">
          <span className="scan-result__label">{outcome === 'kill' ? t('scan.next_kill_in') : t('scan.kill_ready_in')}</span>
          <span className="scan-result__time">{remaining(clock, killReadyAt)}</span>
        </div>
      )}
      {/* Its click reaches the layer, which closes. */}
      <Button tone="neutral" size="l" className="scan-wide">
        {t('common.ok')}
      </Button>
    </Layer>
  );
}
