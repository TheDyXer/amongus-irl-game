import { useState, type ReactNode } from 'react';
import { CrewBot, OutlinedText } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { unlockAudio } from '../sound';
import './kiosk.css';

/** A full-screen TAP TO START button before the view: the tap unlocks sound and full screen. */
export default function Kiosk({ children, lowMotion }: { children: ReactNode; lowMotion: boolean }) {
  const t = useT();
  const [started, setStarted] = useState(false);
  if (started) return children;

  const start = () => {
    void unlockAudio();
    // Missing on iPhones and refused on some TVs: the page works without it.
    document.documentElement.requestFullscreen?.()?.catch(() => undefined);
    setStarted(true);
  };
  return (
    <button type="button" className="kiosk backdrop" onClick={start} autoFocus>
      <span className={cx('kiosk__bot', !lowMotion && 'kiosk__bot--float')}>
        <CrewBot color="#2CC7C0" shadow="#178A86" size={160} />
      </span>
      <OutlinedText className="kiosk__title">{t('common.app_name')}</OutlinedText>
      <span className="kiosk__start">{t('common.tap_to_start')}</span>
      <span className="kiosk__hint">{t('common.tap_to_start_hint')}</span>
    </button>
  );
}
