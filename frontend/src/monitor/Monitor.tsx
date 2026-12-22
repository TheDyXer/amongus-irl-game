import { useEffect, type ReactNode } from 'react';
import { useCamFrames } from '../api/cams';
import { useNow } from '../api/state';
import type { Lang, Monitor as MonitorState } from '../api/types';
import { Plate } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { DeadPicture, Feed } from './Feed';
import { layoutFor } from './layout';
import { formatClock } from './tiles';
import './monitor.css';

function Countdown({ endsAt }: { endsAt: number }) {
  return (
    <div className="monitor__clock" role="timer">
      {formatClock(endsAt - useNow())}
    </div>
  );
}

/** The steel camera monitor of design/mockups/Main.dc.html, centred in its parent. */
export function Monitor({ monitor, watching, lowMotion, lang }: {
  monitor: MonitorState;
  watching: boolean;
  lowMotion: boolean;
  lang: Lang;
}) {
  const t = useT();
  const { mode, tiles } = monitor;
  // Lost windows stay subscribed, so their picture is back at once when the signal returns.
  useCamFrames(mode === 'cams' ? tiles.map((tile) => tile.slot) : [], 30, 'device');

  // Now, not at the first lost signal: until it is here, TvStatic is a plain grey.
  useEffect(() => {
    new Image().src = '/static.png';
  }, []);

  let screen: ReactNode;
  if (mode === 'meeting') {
    screen = (
      <div className="monitor__screen monitor__screen--dark">
        <div className="monitor__meeting">{t('monitor.meeting')}</div>
        {monitor.ends_at !== null && <Countdown endsAt={monitor.ends_at} />}
        <div className="monitor__hint">{t('monitor.meeting_hint')}</div>
      </div>
    );
  } else if (mode === 'cams_off' || (mode === 'cams' && !tiles.length)) {
    screen = (
      <div className="monitor__screen monitor__screen--dark">
        <Plate className="monitor__notice">{t(mode === 'cams' ? 'monitor.no_signal' : 'monitor.cams_off')}</Plate>
      </div>
    );
  } else if (!tiles.length) {
    // The contract sends no tiles outside `cams`: comms down is then one full window of static.
    screen = (
      <div className="monitor__screen">
        <DeadPicture text={t('monitor.comms_down')} alert lowMotion={lowMotion} />
      </div>
    );
  } else {
    const cells = layoutFor(tiles.length as 1 | 2 | 3 | 4);
    screen = (
      <div className="monitor__grid">
        {tiles.map((tile, i) => (
          <Feed key={tile.slot} tile={tile} cell={cells[i]} commsDown={mode === 'comms_down'} lowMotion={lowMotion} />
        ))}
      </div>
    );
  }

  return (
    <section className="monitor" lang={lang} aria-label={t('monitor.title')}>
      <div className={cx('monitor__lamp', watching && 'monitor__lamp--on')} />
      {screen}
    </section>
  );
}
