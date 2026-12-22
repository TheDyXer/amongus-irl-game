import { useRef } from 'react';
import { useServer } from '../api/state';
import type { PlayerView } from '../api/types';
import { Button } from '../components';
import { useT } from '../i18n';
import { ConfirmButton } from '../views/gm/parts';
import { ownLeave } from './closing';

export function LeaveButton() {
  const t = useT();
  const { connected, send } = useServer();
  return (
    <ConfirmButton
      label={t('play.leave')}
      confirm={t('play.leave_confirm')}
      disabled={!connected}
      onConfirm={() => {
        ownLeave.ref = send({ type: 'leave' });
      }}
    />
  );
}

/** The button in the corner of every screen: the player's own code, and leaving. */
export default function Menu({ view }: { view: PlayerView }) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  return (
    <>
      <button type="button" className="play-menu-btn" aria-label={t('play.menu')} onClick={() => dialog.current?.showModal()}>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M4 6 H20 M4 12 H20 M4 18 H20" />
        </svg>
      </button>
      <dialog ref={dialog} className="play-menu" aria-label={t('play.menu')}>
        <h2 className="play-h2">{t('play.your_code')}</h2>
        <p className="play-code">{view.me.short_code}</p>
        <p className="play-small">{t('play.code_hint')}</p>
        {view.phase.phase === 'lobby' ? <LeaveButton /> : <p className="play-small">{t('play.leave_later')}</p>}
        <Button tone="neutral" onClick={() => dialog.current?.close()}>
          {t('common.close')}
        </Button>
      </dialog>
    </>
  );
}
