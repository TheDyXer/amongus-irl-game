import { useEffect, useEffectEvent, useRef, useState, type Ref } from 'react';
import { useServer } from '../api/state';
import type { ScreenView, SecurityBody } from '../api/types';
import { Button, OutlinedText, Plate } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { Monitor } from '../monitor/Monitor';
import { hissDue, lostEdges } from '../monitor/tiles';
import Overlay from '../screens/Overlay';
import { play } from '../sound';
import './kiosk.css';

const KEEPALIVE_MS = 30_000;
/** The server takes two `use_open` per second: one sent after that still counts if the first was dropped. */
const RESEND_MS = 1_100;
const IDLE_MS = 90_000;
const ANSWER_S = 10;
/** The close sweep (0.1 s) and fade (0.3 s) of kiosk.css. */
const CLOSING_MS = 400;

/** The empty Security room, from design/mockups/Main.dc.html. */
function Room() {
  return (
    <>
      <div className="room__floor">
        <svg viewBox="0 0 1280 290" preserveAspectRatio="none" aria-hidden="true">
          <path
            d="M0 90 H1280 M0 190 H1280 M160 0 L60 290 M420 0 L380 290 M640 0 L640 290 M860 0 L900 290 M1120 0 L1220 290"
            stroke="#4b5560"
            strokeWidth={4}
            fill="none"
          />
        </svg>
      </div>
      <svg className="room__console" viewBox="0 0 760 360" aria-hidden="true">
        <g fill="#0f2a2e" stroke="#0b0e13" strokeWidth={5}>
          <rect x={150} y={20} width={460} height={208} rx={18} fill="#4e5a6c" strokeWidth={8} />
          <rect x={172} y={44} width={200} height={78} rx={6} />
          <rect x={388} y={44} width={200} height={78} rx={6} />
          <rect x={172} y={134} width={200} height={78} rx={6} />
          <rect x={388} y={134} width={200} height={78} rx={6} />
        </g>
        <path
          d="M186 64 H300 M186 84 H342 M402 64 H520 M402 98 H560 M186 154 H330 M186 188 H282 M402 170 H540 M402 192 H500"
          stroke="#1f5c63"
          strokeWidth={5}
          strokeLinecap="round"
          fill="none"
        />
        <circle cx={380} cy={20} r={10} fill="#5a1616" stroke="#0b0e13" strokeWidth={5} />
        <rect x={366} y={226} width={28} height={18} fill="#3a4453" stroke="#0b0e13" strokeWidth={5} />
        <path d="M40 262 L720 262 L744 340 L16 340 Z" fill="#3a4453" stroke="#0b0e13" strokeWidth={8} strokeLinejoin="round" />
        <rect x={40} y={240} width={680} height={28} rx={8} fill="#6b7a90" stroke="#0b0e13" strokeWidth={6} />
        <rect x={300} y={246} width={160} height={14} rx={4} fill="#2a313c" />
      </svg>
    </>
  );
}

function WatchIcon() {
  return (
    <svg viewBox="0 0 120 100" aria-hidden="true">
      <rect x={8} y={6} width={104} height={70} rx={10} fill="#ffffff" stroke="#0b0e13" strokeWidth={7} />
      <g fill="#0b0e13">
        <rect x={20} y={16} width={36} height={22} rx={3} />
        <rect x={64} y={16} width={36} height={22} rx={3} />
        <rect x={20} y={44} width={36} height={22} rx={3} />
        <rect x={64} y={44} width={36} height={22} rx={3} />
      </g>
      <path d="M50 76 L44 94 H76 L70 76" fill="#ffffff" stroke="#0b0e13" strokeWidth={7} strokeLinejoin="round" />
    </svg>
  );
}

function StillWatching({ onStay, onTimeout, stayRef }: {
  onStay: () => void;
  onTimeout: () => void;
  stayRef: Ref<HTMLButtonElement>;
}) {
  const t = useT();
  const [left, setLeft] = useState(ANSWER_S);
  const tick = useEffectEvent(() => (left > 1 ? setLeft(left - 1) : onTimeout()));
  useEffect(() => {
    const timer = setInterval(() => tick(), 1000);
    return () => clearInterval(timer);
  }, []);
  return (
    <div className="ask" role="alertdialog" aria-labelledby="ask-title" aria-describedby="ask-body">
      <h2 id="ask-title" className="ask__title">{t('common.still_watching')}</h2>
      <p id="ask-body" className="ask__body">{t('common.still_watching_body', { count: left })}</p>
      <Button tone="primary" size="l" onClick={onStay} ref={stayRef} autoFocus>
        {t('common.keep_watching')}
      </Button>
    </div>
  );
}

function Station({ view, body }: { view: ScreenView; body: SecurityBody }) {
  const t = useT();
  const { connected, send } = useServer();
  const [phase, setPhase] = useState<'idle' | 'open' | 'closing'>('idle');
  const [asking, setAsking] = useState(false);
  const watchButton = useRef<HTMLButtonElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const stayButton = useRef<HTMLButtonElement>(null);
  /** The server has said `using` since this monitor opened on this connection. */
  const confirmed = useRef(false);
  const seenTiles = useRef(body.monitor.tiles);
  const hissed = useRef(new Map<number, number>());
  const open = phase === 'open';
  /** A splash covers the whole station. */
  const covered = body.game.overlay !== null;

  const watch = () => {
    play('open');
    setPhase('open');
  };
  const close = () => {
    play('close');
    setAsking(false);
    setPhase('closing');
  };

  // Runs again after a reconnect: the new connection knows nothing about the open monitor.
  // Every way out (the close button, no answer, a view change) ends "using" in the cleanup.
  useEffect(() => {
    confirmed.current = false;
    if (!open || !connected) return;
    const use = () => send({ type: 'use_open' });
    use();
    const resend = setTimeout(use, RESEND_MS);
    const keepalive = setInterval(use, KEEPALIVE_MS);
    return () => {
      clearTimeout(resend);
      clearInterval(keepalive);
      send({ type: 'use_close' });
    };
  }, [open, connected, send]);

  const onServerState = useEffectEvent(() => {
    const { tiles } = body.monitor;
    const lost = lostEdges(seenTiles.current, tiles);
    seenTiles.current = tiles;
    if (!open) return;
    if (hissDue(lost, hissed.current, performance.now())) play('static');
    // Only an end after a confirmed start counts: the first states still say `using: false`.
    if (body.using) confirmed.current = true;
    else if (confirmed.current) close();
  });
  // Per server message, not per value: a reconnect alone must not confirm with the old state.
  useEffect(() => onServerState(), [body]);

  useEffect(() => {
    if (covered) return;
    if (phase === 'idle') watchButton.current?.focus();
    if (phase === 'open') (asking ? stayButton : closeButton).current?.focus();
  }, [phase, covered, asking]);

  useEffect(() => {
    if (phase !== 'closing') return;
    const timer = setTimeout(() => setPhase('idle'), CLOSING_MS);
    return () => clearTimeout(timer);
  }, [phase]);

  useEffect(() => {
    if (!open || asking) return;
    let timer: ReturnType<typeof setTimeout>;
    const restart = () => {
      clearTimeout(timer);
      timer = setTimeout(() => setAsking(true), IDLE_MS);
    };
    restart();
    const inputs = ['pointerdown', 'pointermove', 'keydown'] as const;
    for (const input of inputs) window.addEventListener(input, restart);
    return () => {
      clearTimeout(timer);
      for (const input of inputs) window.removeEventListener(input, restart);
    };
  }, [open, asking]);

  return (
    <main className="security" inert={covered}>
      <div className="room" inert={phase !== 'idle'}>
        <Room />
        <Plate className="room__plate">{t('monitor.security')}</Plate>
        <p className="room__hint">{t('monitor.watch_hint')}</p>
        <button type="button" className="room__watch" onClick={watch} ref={watchButton}>
          <WatchIcon />
          <OutlinedText font="title" className="room__watch-label">{t('monitor.watch')}</OutlinedText>
        </button>
      </div>
      {phase !== 'idle' && (
        <div className={cx('viewer', phase === 'closing' && 'viewer--closing')} inert={phase === 'closing'}>
          <div className="viewer__tv">
            <Monitor monitor={body.monitor} watching={body.watching} lowMotion={view.device.low_motion} lang={view.lang} />
          </div>
          <button type="button" className="viewer__close" aria-label={t('monitor.close')} onClick={close} ref={closeButton} autoFocus>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M5 5 L19 19 M19 5 L5 19" stroke="#ffffff" strokeWidth={4} strokeLinecap="round" fill="none" />
            </svg>
          </button>
          {asking && (
            <StillWatching onTimeout={close} onStay={() => setAsking(false)} stayRef={stayButton} />
          )}
        </div>
      )}
    </main>
  );
}

/** The Security station: the empty room until someone taps WATCH, then the camera monitor. */
export default function Security({ view }: { view: ScreenView }) {
  if (view.body.view !== 'security') return null;
  return (
    <>
      <Station view={view} body={view.body} />
      <Overlay view={view} />
    </>
  );
}
