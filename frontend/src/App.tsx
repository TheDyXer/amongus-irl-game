import { useEffect, useState } from 'react';
import { nextPairPoll, pairStart, publicInfo } from './api/http';
import { connect, useServer, useServerEvent, viewLang, viewVolume } from './api/state';
import type { ScreenView } from './api/types';
import { setLang } from './i18n';
import PlayApp from './play/PlayApp';
import { route } from './route';
import { play, setVolume } from './sound';
import ComingSoon, { OpenedElsewhere } from './views/ComingSoon';
import Comms from './views/Comms';
import Emergency from './views/Emergency';
import Kiosk from './views/Kiosk';
import Pairing, { refusal } from './views/Pairing';
import Security from './views/Security';
import Spectator from './views/Spectator';
import GmApp from './views/gm/GmApp';

function Screen({ view }: { view: ScreenView }) {
  switch (view.body.view) {
    case 'security':
      return <Security view={view} />;
    case 'spectator':
      return <Spectator view={view} />;
    case 'comms':
      return <Comms view={view} />;
    case 'emergency':
      return <Emergency view={view} />;
  }
}

/** "/": make sure the device cookie exists, then follow the server's view. */
function Device() {
  const { view, ended } = useServer();
  const [refused, setRefused] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const start = () => {
      pairStart().then(
        () => {
          if (alive) connect({ as: 'device' });
        },
        (err: unknown) => {
          if (!alive) return;
          setRefused(refusal(err));
          timer = setTimeout(start, nextPairPoll());
        },
      );
    };
    start();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, []);

  // Lives here, not in Pairing: the new screen view arrives (and unmounts Pairing) before the event.
  useServerEvent((e) => {
    if (e.type === 'paired') play('paired');
    if (e.type === 'sound' && view?.kind === 'screen') play(e.name);
  });

  if (ended === 'replaced') return <OpenedElsewhere />;
  if (view?.kind === 'screen') {
    // One Kiosk around every screen view: one tap per page load, also when the GM changes the view.
    return (
      <Kiosk lowMotion={view.device.low_motion}>
        <Screen view={view} />
      </Kiosk>
    );
  }
  return <Pairing view={view?.kind === 'pairing' || view?.kind === 'hello' ? view : null} startRefused={refused} />;
}

export default function App() {
  const { view } = useServer();

  // Before the first view; after a GM logout the last language stays.
  useEffect(() => {
    publicInfo().then(
      (info) => {
        setLang(info.lang);
        setVolume(info.volume);
      },
      () => undefined,
    );
  }, []);

  const lang = view && viewLang(view);
  const volume = view && viewVolume(view);
  useEffect(() => {
    if (lang !== null) setLang(lang);
  }, [lang]);
  useEffect(() => {
    if (volume !== null) setVolume(volume);
  }, [volume]);

  const r = route(location.pathname);
  if (r.kind === 'gm') return <GmApp />;
  if (r.kind === 'device') return <Device />;
  if (r.kind === 'player') return <PlayApp />;
  return <ComingSoon what={r.what} />;
}
