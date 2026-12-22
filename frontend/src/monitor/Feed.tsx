import { CamCanvas } from '../api/cams';
import type { CamTile } from '../api/types';
import { Plate, TvStatic } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import type { Cell } from './layout';

/** TV noise with a flashing message, filling its positioned parent. */
export function DeadPicture({ text, alert, lowMotion }: { text: string; alert: boolean; lowMotion: boolean }) {
  return (
    <>
      <TvStatic lowMotion={lowMotion} />
      <div className="feed__centre">
        <span className={cx('feed__message', alert && 'feed__message--alert')}>{text}</span>
      </div>
    </>
  );
}

/** One camera window. The picture is a canvas, so the whole window is one labelled image. */
export function Feed({ tile, cell, commsDown, lowMotion }: {
  tile: CamTile;
  cell: Cell;
  commsDown: boolean;
  lowMotion: boolean;
}) {
  const t = useT();
  const cam = t('monitor.cam', { n: tile.slot });
  const dead = commsDown ? t('monitor.comms_down') : tile.status === 'lost' ? t('monitor.signal_lost') : null;
  return (
    <div
      className="feed"
      style={{ gridColumn: cell.col, gridRow: cell.row }}
      role="img"
      aria-label={[tile.room, cam, dead ?? t('monitor.live')].filter(Boolean).join(', ')}
    >
      {dead ? (
        <DeadPicture text={dead} alert={commsDown} lowMotion={lowMotion} />
      ) : (
        <>
          <CamCanvas slot={tile.slot} gen={tile.gen} fps={30} as="device" />
          <div className="feed__scan" />
        </>
      )}
      {tile.room && <Plate className="feed__room">{tile.room}</Plate>}
      <span className="feed__cam">{cam}</span>
    </div>
  );
}
