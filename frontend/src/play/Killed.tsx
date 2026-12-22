import { useState } from 'react';
import { send } from '../api/state';
import type { PlayerView } from '../api/types';
import { Button, CrewBot, OutlinedText } from '../components';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { staysDown } from './round';
import { bold } from './scan';
import './scan.css';

/** YOU WERE KILLED, until the player says they have seen it. */
export default function Killed({ view }: { view: PlayerView }) {
  const t = useT();
  // The view in which the button was tapped: the next one brings another screen, or the button back.
  const [sentIn, setSentIn] = useState<PlayerView | null>(null);

  // A kill that lands when a meeting starts leaves no body.
  const down = staysDown(view);
  const { body, shadow } = COLORS[view.me.color];
  return (
    <div className="scan-killed">
      <CrewBot color={body} shadow={shadow} size={150} dead />
      <OutlinedText as="h1" className="scan-killed__title">
        {t('scan.killed_title')}
      </OutlinedText>
      <div className="scan-card scan-killed__card">
        <p className="scan-text">{down ? bold(t('scan.killed_stay')) : t('round.ghost_quiet')}</p>
        <p className="scan-text">{t('scan.killed_silent')}</p>
      </div>
      <Button
        tone="neutral"
        size="l"
        className="scan-wide"
        disabled={sentIn === view}
        onClick={() => {
          if (send({ type: 'ack_death' }) !== null) setSentIn(view);
        }}
      >
        {t('scan.killed_ok')}
      </Button>
      {down && <p className="scan-killed__after">{t('scan.killed_after')}</p>}
    </div>
  );
}
