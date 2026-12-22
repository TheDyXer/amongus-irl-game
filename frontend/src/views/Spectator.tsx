import type { ScreenView } from '../api/types';
import { Monitor } from '../monitor/Monitor';
import Overlay from '../screens/Overlay';
import SpectatorLobby from '../screens/SpectatorLobby';
import './kiosk.css';

/** The TV wall: the lobby, then the monitor, always open. It never counts as using the cameras. */
export default function Spectator({ view }: { view: ScreenView }) {
  if (view.body.view !== 'spectator') return null;
  const { overlay } = view.body.game;
  if (overlay?.kind === 'lobby') return <SpectatorLobby lobby={overlay} lowMotion={view.device.low_motion} />;
  return (
    <>
      <main className="spectator backdrop" inert={overlay !== null}>
        <Monitor monitor={view.body.monitor} watching={view.body.watching} lowMotion={view.device.low_motion} lang={view.lang} />
      </main>
      <Overlay view={view} />
    </>
  );
}
