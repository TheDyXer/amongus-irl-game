import { useEffect, useState } from 'react';
import { useServer } from '../api/state';
import type { CommsBody, ScreenView } from '../api/types';
import { Button, OutlinedText } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { aligned, startAngle, target, turn } from './aim';
import './stations.css';

const HOLD_MS = 1_000;
const RESTORED_MS = 4_000;
const STARS =
  'M60 40 h3 v3 h-3 Z M150 90 h2 v2 h-2 Z M230 30 h3 v3 h-3 Z M330 70 h2 v2 h-2 Z M420 36 h3 v3 h-3 Z M500 110 h2 v2 h-2 Z M96 150 h2 v2 h-2 Z M470 180 h3 v3 h-3 Z';
const WAVES =
  'M48.8 26.8 A30 30 0 0 0 48.8 69.2 M91.2 26.8 A30 30 0 0 1 91.2 69.2 M34.6 12.6 A50 50 0 0 0 34.6 83.4 M105.4 12.6 A50 50 0 0 1 105.4 83.4';

function Sky({ angle, at, hit }: { angle: number; at: number; hit: boolean }) {
  return (
    <svg viewBox="0 0 560 300" aria-hidden="true">
      <path d={STARS} fill="#ffffff" opacity={0.6} />
      <path d="M50 262 A230 230 0 0 1 510 262" fill="none" stroke="#1f2a5e" strokeWidth={3} strokeDasharray="6 10" />
      <g transform={`rotate(${at} 280 262) translate(280 32)`} stroke="#0b0e13" strokeWidth={4}>
        <rect x={-34} y={-9} width={22} height={18} fill="#3D7BF2" />
        <rect x={12} y={-9} width={22} height={18} fill="#3D7BF2" />
        <rect x={-12} y={-13} width={24} height={26} rx={5} fill="#c9d3e1" />
      </g>
      <g transform={`rotate(${angle} 280 262)`}>
        <path
          d={`M280 236 L280 ${hit ? 52 : 120}`}
          stroke={hit ? '#58f07a' : '#ffd400'}
          strokeWidth={6}
          strokeLinecap="round"
          strokeDasharray="4 12"
          fill="none"
        />
        <path d="M236 232 Q280 268 324 232 Z" fill="#c9d3e1" stroke="#0b0e13" strokeWidth={6} strokeLinejoin="round" />
        <path d="M280 248 L280 222" stroke="#0b0e13" strokeWidth={5} strokeLinecap="round" fill="none" />
        <circle cx={280} cy={220} r={6} fill="#FF4D6D" stroke="#0b0e13" strokeWidth={3} />
      </g>
      <path d="M262 300 L280 258 L298 300 Z" fill="#4e5a6c" stroke="#0b0e13" strokeWidth={6} strokeLinejoin="round" />
      <circle cx={280} cy={262} r={9} fill="#6b7a90" stroke="#0b0e13" strokeWidth={4} />
    </svg>
  );
}

function Lamp({ on, tone, label }: { on: boolean; tone: 'red' | 'green'; label: string }) {
  return (
    <div className={cx('stn-lamp', on && `stn-lamp--${tone}`)} aria-hidden="true">
      <span className="stn-lamp__bulb" />
      {label}
    </div>
  );
}

function Restored() {
  const t = useT();
  return (
    <div className="stn-restored" role="alert">
      <svg className="stn-pop" viewBox="0 0 140 112" aria-hidden="true">
        <path d={WAVES} stroke="#0b0e13" strokeWidth={15} strokeLinecap="round" fill="none" />
        <path d={WAVES} stroke="#58f07a" strokeWidth={6} strokeLinecap="round" fill="none" />
        <path d="M70 58 L94 106 L46 106 Z" fill="#58f07a" stroke="#0b0e13" strokeWidth={6} strokeLinejoin="round" />
        <path d="M60 86 H80" stroke="#0b0e13" strokeWidth={5} strokeLinecap="round" fill="none" />
        <circle cx={70} cy={48} r={11} fill="#58f07a" stroke="#0b0e13" strokeWidth={6} />
      </svg>
      <OutlinedText as="h2" className="stn-restored__title stn-pop">{t('station.restored')}</OutlinedText>
      <p className="stn-restored__hint">{t('station.restored_hint')}</p>
    </div>
  );
}

function Relay({ body, lowMotion }: { body: CommsBody; lowMotion: boolean }) {
  const t = useT();
  const { connected, send } = useServer();
  const { sabotaged } = body;
  const [was, setWas] = useState(sabotaged);
  const [restored, setRestored] = useState(false);
  if (was !== sabotaged) {
    setWas(sabotaged);
    setRestored(was);
  }
  const at = target(body.seed);
  const [turned, setTurned] = useState(startAngle(at));
  const angle = sabotaged ? turned : at;
  const hit = aligned(angle, at);
  // Not from an old view: after a reconnect the hold starts again.
  const holding = sabotaged && hit && connected;
  const signal = Math.max(0, 1 - Math.abs(angle - at) / 110);
  const pct = Math.round(signal * 100);
  const status = sabotaged ? (hit ? 'station.hold' : 'station.aim') : 'station.comms_ok';

  // Again every second: the first one can be lost with the connection, and the view ends it.
  useEffect(() => {
    if (!holding) return;
    const timer = setInterval(() => send({ type: 'comms_fixed' }), HOLD_MS);
    return () => clearInterval(timer);
  }, [holding, send]);

  useEffect(() => {
    if (!sabotaged) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'ArrowLeft') setTurned((a) => turn(a, -1));
      if (e.key === 'ArrowRight') setTurned((a) => turn(a, 1));
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [sabotaged]);

  useEffect(() => {
    if (!restored) return;
    const timer = setTimeout(() => setRestored(false), RESTORED_MS);
    return () => clearTimeout(timer);
  }, [restored]);

  return (
    <main className={cx('stn', 'stn--relay', lowMotion && 'stn--still')}>
      <div className="stn-relay">
        <div className="stn-relay__top">
          <div className="stn-relay__left">
            <div className="stn-relay__head">
              <h1 className="stn-relay__title">{t('station.comms_title')}</h1>
              {sabotaged && (
                <div className="stn-relay__down">
                  <span className="stn-flash">{t('monitor.comms_down')}</span>
                </div>
              )}
            </div>
            <div className="stn-relay__sky" role="img" aria-label={t('station.dish', { pct })}>
              <Sky angle={angle} at={at} hit={hit} />
              <div className="stn-scan" />
            </div>
          </div>
          <div className="stn-relay__side">
            <div className="stn-relay__lamps">
              <Lamp on={sabotaged} tone="red" label={t('station.lamp_no_signal')} />
              <Lamp on={!sabotaged} tone="green" label={t('station.lamp_signal_ok')} />
            </div>
            <div className="stn-meter" aria-hidden="true">
              <span className="stn-meter__label">{t('station.signal')}</span>
              <span className="stn-meter__pct">{pct}%</span>
              <div className="stn-meter__bars">
                {Array.from({ length: 10 }, (_, i) => (
                  <span key={i} className={cx(i < Math.round(signal * 10) && 'stn-meter__on')} />
                ))}
              </div>
              <div className="stn-scan" />
            </div>
            <div className={cx('stn-relay__status', holding && 'stn-relay__status--hold')}>
              <span role="status">{t(connected ? status : 'common.reconnecting')}</span>
              {holding && (
                <div className="stn-hold">
                  <div className="stn-hold__fill" />
                </div>
              )}
            </div>
          </div>
        </div>
        <div className="stn-relay__controls">
          <p className="stn-relay__hint">{t(sabotaged ? 'station.comms_hint' : 'station.comms_idle_hint')}</p>
          <div className="stn-relay__turns">
            <Button tone="neutral" size="l" disabled={!sabotaged || turn(turned, -1) === turned} onClick={() => setTurned((a) => turn(a, -1))}>
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M15 4 L7 12 L15 20" stroke="currentColor" strokeWidth={4} strokeLinecap="round" strokeLinejoin="round" fill="none" />
              </svg>
              {t('station.turn_left')}
            </Button>
            <Button tone="neutral" size="l" disabled={!sabotaged || turn(turned, 1) === turned} onClick={() => setTurned((a) => turn(a, 1))}>
              {t('station.turn_right')}
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M9 4 L17 12 L9 20" stroke="currentColor" strokeWidth={4} strokeLinecap="round" strokeLinejoin="round" fill="none" />
              </svg>
            </Button>
          </div>
        </div>
        {restored && <Restored />}
      </div>
    </main>
  );
}

/** The Comms station: aim the dish at the satellite and hold it there to end a sabotage. */
export default function Comms({ view }: { view: ScreenView }) {
  if (view.body.view !== 'comms') return null;
  // A new sabotage has a new seed: the dish starts over.
  return <Relay key={view.body.seed} body={view.body} lowMotion={view.device.low_motion} />;
}
