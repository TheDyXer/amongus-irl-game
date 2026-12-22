import { useEffect, useRef, useState } from 'react';
import { useServer } from '../api/state';
import type { EmergencyBody, EmergencyState, PublicPlayer, ScreenView } from '../api/types';
import { Button, CrewBot, OutlinedText } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { remaining, useClock } from '../play/time';
import { COLORS } from '../theme/colors';
import { codeKey } from './gm/logic';
import './stations.css';

/** The second tap of a double tap on the big button lands on a caller: it must not call a meeting. */
const ARM_MS = 400;
/** A list that nobody picks from closes: the next guest must find the big button, not somebody else's question. */
const ASK_MS = 20_000;

const STATUS: Record<EmergencyState, string> = {
  idle: 'station.status_idle',
  ready: 'station.status_ready',
  cooldown: 'station.status_cooldown',
  locked: 'monitor.comms_down',
  meeting: 'station.status_meeting',
};

/** The torn edges of the band, from the mock-up. */
const JAG = (() => {
  const teeth = Array.from({ length: 32 }, (_, i) => i * 32);
  const top = teeth.map((x) => `L${x + 16} 4 L${x + 32} 30`).join(' ');
  const bottom = teeth.map((x) => `L${1008 - x} 376 L${992 - x} 350`).join(' ');
  return `M0 30 ${top} L1024 350 ${bottom} Z`;
})();

function Bot({ player, className }: { player: PublicPlayer; className: string }) {
  const { body, shadow } = COLORS[player.color];
  return (
    <span className={cx('stn-bot', className)}>
      <CrewBot color={body} shadow={shadow} />
    </span>
  );
}

function Stand() {
  return (
    <svg className="stn-button__stand" viewBox="0 0 720 420" aria-hidden="true">
      <ellipse cx={360} cy={348} rx={290} ry={48} fill="#414b57" />
      <g stroke="#0b0e13" strokeWidth={8} strokeLinejoin="round">
        <path d="M252 336 L252 348 A108 26 0 0 0 468 348 L468 336 Z" fill="#2f3845" />
        <ellipse cx={360} cy={336} rx={108} ry={26} fill="#3a4454" />
        <path d="M320 180 L320 336 A40 10 0 0 0 400 336 L400 180 Z" fill="#3a4454" />
      </g>
      <rect x={334} y={190} width={12} height={148} fill="#46515f" />
      <g stroke="#0b0e13" strokeWidth={8} strokeLinejoin="round">
        <path d="M30 136 L30 162 A330 92 0 0 0 690 162 L690 136 Z" fill="#3f4853" />
        <ellipse cx={360} cy={136} rx={330} ry={92} fill="#56616d" />
      </g>
      <ellipse cx={360} cy={136} rx={296} ry={80} fill="none" stroke="#63707d" strokeWidth={5} />
    </svg>
  );
}

function BigButton() {
  return (
    <svg viewBox="0 0 360 300" aria-hidden="true">
      <path d="M4 224 L4 246 A176 49 0 0 0 356 246 L356 224 Z" fill="#3a4454" stroke="#0b0e13" strokeWidth={8} strokeLinejoin="round" />
      <ellipse cx={180} cy={224} rx={176} ry={49} fill="#4e5a6c" stroke="#0b0e13" strokeWidth={8} />
      <g fill="#8593a6" stroke="#0b0e13" strokeWidth={2.5}>
        <circle cx={28} cy={224} r={4.5} />
        <circle cx={48.4} cy={245.3} r={4.5} />
        <circle cx={311.6} cy={245.3} r={4.5} />
        <circle cx={332} cy={224} r={4.5} />
      </g>
      <ellipse cx={180} cy={224} rx={140} ry={38} fill="none" stroke="#ffd400" strokeWidth={7} strokeDasharray="20 14" />
      <g className="stn-button__cap">
        <path d="M104 168 L104 224 A76 21 0 0 0 256 224 L256 168 Z" fill="#b81818" stroke="#0b0e13" strokeWidth={7} strokeLinejoin="round" />
        <ellipse cx={180} cy={168} rx={76} ry={21} fill="#ff4747" stroke="#0b0e13" strokeWidth={7} />
        <ellipse cx={156} cy={161} rx={28} ry={6} fill="#ff8a80" />
      </g>
    </svg>
  );
}

function Cooldown({ until }: { until: number }) {
  const t = useT();
  const { now } = useServer();
  const clock = useClock(now());
  return (
    <div className="stn-button__wait" role="timer">
      <span>{t('station.cooldown')}</span>
      <span className="stn-button__clock">{remaining(clock, until)}</span>
    </div>
  );
}

function WhoCalls({ callers, busy, refusal, onPick, onCancel }: {
  callers: EmergencyBody['callers'];
  /** A call is on its way, or the server is out of reach. */
  busy: boolean;
  refusal: string | null;
  onPick: (player: PublicPlayer) => void;
  onCancel: () => void;
}) {
  const t = useT();
  const [armed, setArmed] = useState(false);
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const timer = setTimeout(() => setArmed(true), ARM_MS);
    return () => clearTimeout(timer);
  }, []);
  const pick = (player: PublicPlayer) => {
    if (!armed) return;
    onPick(player);
    // The picked button is disabled while the call is on its way: without focus in here, Escape is dead.
    cancel.current?.focus();
  };
  return (
    // Takes the focus of a tap beside the buttons (the second half of a double tap): without focus in here, Escape is dead.
    <div
      className="stn-shade"
      tabIndex={-1}
      onKeyDown={(e) => {
        if (e.key === 'Escape') onCancel();
      }}
    >
      <div
        className={cx('stn-who', callers.length > 9 && 'stn-who--many')}
        role="dialog"
        aria-modal="true"
        aria-label={t('station.who')}
      >
        <OutlinedText as="h2" className="stn-who__title">{t('station.who')}</OutlinedText>
        <p className="stn-who__hint">
          {t(callers.some(({ can_call }) => can_call) ? 'station.who_hint' : 'station.who_none')}
        </p>
        {refusal && (
          <p className="stn-who__refusal" role="alert">
            {t(codeKey(refusal))}
          </p>
        )}
        <div className="stn-who__grid">
          {callers.map(({ player, can_call }) => (
            <button
              key={player.id}
              type="button"
              className="stn-caller"
              disabled={busy || !can_call}
              aria-disabled={!armed}
              onClick={() => pick(player)}
            >
              <Bot player={player} className="stn-caller__bot" />
              <span className="stn-caller__text">
                <span className="stn-caller__name">{player.name}</span>
                {!can_call && <span className="stn-caller__used">{t('station.meeting_used')}</span>}
              </span>
            </button>
          ))}
        </div>
        <Button tone="neutral" size="l" className="stn-who__cancel" onClick={onCancel} ref={cancel} autoFocus>
          {t('common.cancel')}
        </Button>
      </div>
    </div>
  );
}

function MeetingBand({ caller, noneLeft }: { caller: PublicPlayer | null; noneLeft: boolean }) {
  const t = useT();
  return (
    <div className="stn-shade">
      <div className="stn-band" role="alert">
        <svg className="stn-band__jag" viewBox="0 0 1024 380" preserveAspectRatio="none" aria-hidden="true">
          <path d={JAG} fill="#c01818" />
          <rect x={0} y={30} width={1024} height={320} fill="#141a24" />
        </svg>
        {caller && <Bot player={caller} className="stn-band__bot stn-pop" />}
        <OutlinedText as="h2" className="stn-band__title stn-pop">{t('station.meeting_called')}</OutlinedText>
        <p className="stn-band__line">
          {caller ? t('station.called_by', { name: caller.name }) : t('station.everyone')}
        </p>
        {caller && noneLeft && <p className="stn-band__used">{t('station.none_left', { name: caller.name })}</p>}
      </div>
    </div>
  );
}

function Station({ body, lowMotion }: { body: EmergencyBody; lowMotion: boolean }) {
  const t = useT();
  const { connected, send, lastError } = useServer();
  const { state, callers, cooldown_until } = body;
  const [asking, setAsking] = useState(false);
  /** The last call sent from here; the server answers with a meeting or with an error for this id. */
  const [call, setCall] = useState<{ id: string; caller: PublicPlayer } | null>(null);
  const button = useRef<HTMLButtonElement>(null);

  const [was, setWas] = useState(state);
  if (was !== state) {
    setWas(state);
    setAsking(false);
    // Kept for the meeting it started, never for a later one.
    if (state !== 'meeting') setCall(null);
  }
  // The answer to a call is lost with its connection.
  if (!connected && call) setCall(null);

  const refusal = call && lastError?.ref === call.id ? lastError.code : null;
  const caller = call && !refusal ? call.caller : null;
  const ready = state === 'ready' && connected;

  useEffect(() => {
    if (asking) return () => button.current?.focus();
  }, [asking]);

  const pick = (player: PublicPlayer) => {
    const id = send({ type: 'call_meeting', player_id: player.id });
    if (id) setCall({ id, caller: player });
  };
  const close = () => {
    setAsking(false);
    setCall(null);
  };

  // Starts again after a refusal; while a call is on its way the answer closes the list.
  useEffect(() => {
    if (!asking || caller) return;
    const timer = setTimeout(close, ASK_MS);
    return () => clearTimeout(timer);
  }, [asking, caller]);

  return (
    <main className={cx('stn', 'stn--button', `stn--${state}`, lowMotion && 'stn--still')}>
      <div className="stn-floor" />
      <div className="stn-button" inert={asking || state === 'meeting'}>
        <h1 className="stn-button__title">{t('station.button_title')}</h1>
        <div className="stn-button__status" role="status">
          <span className="stn-button__lamp" />
          {t(connected ? STATUS[state] : 'common.reconnecting')}
        </div>
        <Stand />
        <button
          type="button"
          className="stn-button__press"
          aria-label={t('station.press')}
          disabled={!ready}
          onClick={() => setAsking(true)}
          ref={button}
        >
          <BigButton />
        </button>
        {state === 'cooldown' && cooldown_until !== null && <Cooldown until={cooldown_until} />}
        {state === 'locked' && (
          <p className="stn-button__locked" role="alert">
            <span className="stn-flash">{t('station.locked')}</span>
          </p>
        )}
        <p className="stn-button__foot">{t(state === 'idle' ? 'station.idle_hint' : 'station.meetings_limited')}</p>
      </div>
      {asking && (
        <WhoCalls callers={callers} busy={!connected || caller !== null} refusal={refusal} onPick={pick} onCancel={close} />
      )}
      {state === 'meeting' && (
        <MeetingBand
          caller={caller}
          noneLeft={callers.some(({ player, can_call }) => player.id === caller?.id && !can_call)}
        />
      )}
    </main>
  );
}

/** The Emergency station: the big button, then "who is calling?", then the meeting. */
export default function Emergency({ view }: { view: ScreenView }) {
  return view.body.view === 'emergency' ? <Station body={view.body} lowMotion={view.device.low_motion} /> : null;
}
