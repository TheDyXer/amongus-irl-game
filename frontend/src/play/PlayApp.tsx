import { useEffect, useRef, useState, type ComponentType } from 'react';
import { ApiError } from '../api/http';
import { playerMe, relink } from '../api/player';
import { backoffDelay, connect, disconnect, reconnect, useServer, useServerEvent, wake } from '../api/state';
import type { PlayerView, ScanResultEvent } from '../api/types';
import { Button } from '../components';
import { useT } from '../i18n';
import { play, unlockAudio } from '../sound';
import { OpenedElsewhere, Splash } from '../views/ComingSoon';
import { codeKey } from '../views/gm/logic';
import { failureKey, isQuiet } from '../views/gm/parts';
import { closing, joinNotice, ownLeave, type Gone } from './closing';
import Crew from './Crew';
import Ended from './Ended';
import Ghost from './Ghost';
import Join from './Join';
import Killed from './Killed';
import Lobby from './Lobby';
import Meeting from './Meeting';
import Menu from './Menu';
import { storePending, takePending } from './pending';
import Reveal from './Reveal';
import Saboteur from './Saboteur';
import { SendScan } from './ScanButton';
import ScanResult from './ScanResult';
import { screenFor, type ScreenName } from './screen';
import { ticketFrom } from './ticket';
import { useWakeLock } from './wakelock';
import './play.css';

const SCREENS: Record<ScreenName, ComponentType<{ view: PlayerView }>> = {
  lobby: Lobby,
  reveal: Reveal,
  killed: Killed,
  ghost: Ghost,
  crew: Crew,
  saboteur: Saboteur,
  meeting: Meeting,
  ended: Ended,
};

const TOAST_MS = 5000;
/** A scan without an answer for this long: the connection may be dead without a sign. */
const SCAN_ANSWER_MS = 4000;

/** Every page of a player's phone: /join, /play and the links on badges and task spots. */
export default function PlayApp() {
  const t = useT();
  const [page, setPage] = useState<'start' | 'join' | 'play'>('start');
  // Outlives a game: after leaving, the code of the same lobby is still known.
  const [code, setCode] = useState(() => (new URLSearchParams(location.search).get('c') ?? '').trim().toUpperCase());

  /** The move link's request. In a ref, because StrictMode runs the effect twice and a ticket works once. */
  const move = useRef<Promise<void> | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [gone, setGone] = useState<Gone | null>(null);

  // Changes the page without loading it again: a reload would lose the sound that a tap has unlocked.
  const go = (to: 'join' | 'play', joinCode = code) => {
    history.replaceState(null, '', to === 'join' && joinCode ? `/join?c=${encodeURIComponent(joinCode)}` : `/${to}`);
    setCode(joinCode);
    setRefused(null);
    setGone(null);
    setPage(to);
  };

  useEffect(() => {
    storePending(location.pathname, Date.now());
    const link = ticketFrom(location.pathname, location.search);
    // The token of a badge and the ticket of a move must not stay in the address bar.
    if (link) history.replaceState(null, '', link.address);
    else if (!location.pathname.startsWith('/join')) history.replaceState(null, '', '/play');
    // The ticket wins over a session that this phone may have: the game master sent it this player.
    if (link) move.current = link.ticket ? relink({ ticket: link.ticket }) : Promise.reject(new ApiError('err.bad_ticket', 403));
    let mounted = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let attempt = 0;
    /** `badLink`: why the move link did not work. Only a phone without a player is told: the others go on with their game. */
    const ask = (badLink: string | null) => {
      playerMe().then(
        ({ joined }) => {
          if (!mounted) return;
          go(joined ? 'play' : 'join');
          if (!joined) setRefused(badLink);
        },
        () => {
          if (mounted) timer = setTimeout(() => ask(badLink), backoffDelay(attempt++));
        },
      );
    };
    if (move.current) {
      move.current.then(
        () => {
          if (mounted) go('play');
        },
        (err: unknown) => {
          if (mounted) ask(failureKey(err));
        },
      );
    } else {
      ask(null);
    }
    return () => {
      mounted = false;
      clearTimeout(timer);
    };
  }, []);

  // Browsers allow sound only after a tap, and an iPhone takes it back after a call or a lock.
  useEffect(() => {
    const unlock = () => void unlockAudio();
    document.addEventListener('click', unlock);
    return () => document.removeEventListener('click', unlock);
  }, []);

  if (page === 'start') return <Splash title={t('common.app_name')} text={t('common.connecting')} />;
  if (page === 'play') {
    return (
      <Game
        onGone={() => {
          go('join');
          setGone(ownLeave.ref === null ? 'lost' : 'left');
        }}
      />
    );
  }
  return (
    <main className="play-shell is-join">
      <Join
        code={code}
        notice={joinNotice(refused, gone)}
        onTry={() => {
          setRefused(null);
          setGone(null);
        }}
        onJoined={(used) => go('play', used)}
      />
    </main>
  );
}

/** The player's session: the socket, and the screen its last view asks for. */
function Game({ onGone }: { onGone: () => void }) {
  const t = useT();
  const { view, connected, ended, unopened, send, lastError } = useServer();
  const [result, setResult] = useState<{ id: number; event: ScanResultEvent } | null>(null);
  /** The id of the scan that waits for its answer. */
  const [scan, setScan] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ key: string } | null>(null);
  const player = view?.kind === 'player' ? view : null;
  const screen = player && screenFor(player);
  useWakeLock();

  useEffect(() => {
    connect({ as: 'player' });
    return disconnect;
  }, []);

  const next = closing(ended, unopened);
  useEffect(() => {
    if (next === 'join') onGone();
    if (next !== 'check') return;
    let current = true;
    playerMe().then(
      ({ joined }) => {
        if (current && !joined) onGone();
      },
      () => undefined, // the server is away: the socket keeps trying
    );
    return () => {
      current = false;
    };
  }, [next, unopened]);

  useEffect(() => {
    if (ended) return; // the game runs in another tab: a new socket would take it from there
    const onShow = () => {
      if (!document.hidden) wake();
    };
    window.addEventListener('online', reconnect);
    document.addEventListener('visibilitychange', onShow);
    return () => {
      window.removeEventListener('online', reconnect);
      document.removeEventListener('visibilitychange', onShow);
    };
  }, [ended]);

  const sendScan = (token: string) => {
    const id = send({ type: 'scan', token });
    if (id !== null) setScan(id);
    return id !== null;
  };
  // Never sent again by itself: it may have worked, and only the answer was lost.
  useEffect(() => {
    if (scan === null || ended) return; // in another tab now: a new socket would take the game back
    const timer = setTimeout(() => {
      setScan(null);
      setNotice({ key: 'scan.no_answer' });
      reconnect();
    }, SCAN_ANSWER_MS);
    return () => clearTimeout(timer);
  }, [scan, ended]);

  const ready = connected && player !== null;
  useEffect(() => {
    if (!ready) return;
    ownLeave.ref = null; // after a reconnect the player is still there: the LEAVE got lost
    const token = takePending(Date.now());
    if (token !== null) sendScan(token);
  }, [ready]);

  useEffect(() => {
    if (lastError?.ref === ownLeave.ref) ownLeave.ref = null; // refused
    if (lastError?.ref === scan) setScan(null);
  }, [lastError]);

  useServerEvent((e) => {
    if (e.type === 'sound') play(e.name);
    // The server sends no `sound` event with a kill.
    if (e.type === 'killed') {
      play('kill');
      navigator.vibrate?.([300, 100, 300]);
    }
    if (e.type === 'scan_result') {
      setScan(null);
      setResult((last) => ({ id: (last?.id ?? 0) + 1, event: e }));
    }
  });

  // A result must not hide the death or the meeting that comes next. Its own meeting (a report) is there before it.
  useEffect(() => setResult(null), [screen]);

  if (next === 'elsewhere') return <OpenedElsewhere />;
  if (!player || !screen) return <Splash title={t('common.app_name')} text={t('common.connecting')} />;
  const Screen = SCREENS[screen];
  return (
    <main className="play-shell">
      <div className="play-bar">
        <p role="status">{!connected && t('common.reconnecting')}</p>
        {/* A new screen closes the menu: it must not hide a death or a meeting. */}
        <Menu key={screen} view={player} />
      </div>
      <div className="play-stage" data-testid={`screen-${screen}`}>
        <SendScan value={sendScan}>
          <Screen view={player} />
        </SendScan>
      </div>
      {result && <ScanResult key={result.id} event={result.event} onClose={() => setResult(null)} />}
      <Refusal notice={notice} />
    </main>
  );
}

/** The last refused action or `notice`, for 5 s; a form that shows its own refusal keeps it quiet. */
function Refusal({ notice }: { notice: { key: string } | null }) {
  const t = useT();
  const { lastError } = useServer();
  const [shown, setShown] = useState<{ key: string } | null>(null);
  const seen = useRef(lastError);

  useEffect(() => {
    if (lastError === seen.current) return;
    seen.current = lastError;
    if (!lastError || isQuiet(lastError.ref)) return;
    setShown({ key: codeKey(lastError.code) });
  }, [lastError]);

  useEffect(() => {
    if (notice) setShown(notice);
  }, [notice]);

  useEffect(() => {
    if (!shown) return;
    const timer = setTimeout(() => setShown(null), TOAST_MS);
    return () => clearTimeout(timer);
  }, [shown]);

  return (
    <div className="play-toasts" role="status">
      {shown && (
        <div className="play-toast">
          <p>{t(shown.key)}</p>
          <Button tone="neutral" onClick={() => setShown(null)}>
            {t('common.ok')}
          </Button>
        </div>
      )}
    </div>
  );
}
