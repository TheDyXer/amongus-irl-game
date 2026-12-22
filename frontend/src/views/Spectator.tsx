import type { ScreenView } from '../api/types';
import { Monitor } from '../monitor/Monitor';
import './kiosk.css';

/** The TV wall: the monitor, always open. It never counts as using the cameras. */
export default function Spectator({ view }: { view: ScreenView }) {
  if (view.body.view !== 'spectator') return null;
  return (
    <main className="spectator backdrop">
      <Monitor monitor={view.body.monitor} watching={view.body.watching} lowMotion={view.device.low_motion} lang={view.lang} />
    </main>
  );
}
