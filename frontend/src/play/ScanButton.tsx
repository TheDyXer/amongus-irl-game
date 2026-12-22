import { createContext, use, useState } from 'react';
import { Button } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { play } from '../sound';
import Scanner from './Scanner';
import './scan.css';

/** Sends a scan and waits for its answer; false while offline. */
export const SendScan = createContext<(token: string) => boolean>(() => false);

/** The one SCAN button: opens the scanner and sends what it finds. The answer comes as a `scan_result` event. */
export default function ScanButton({ className }: { className?: string }) {
  const t = useT();
  const send = use(SendScan);
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button tone="primary" size="l" className={cx('scan-button', className)} onClick={() => setOpen(true)}>
        <svg viewBox="0 0 44 44" aria-hidden="true">
          <g fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round">
            <path d="M3 14 V8 Q3 3 8 3 H14 M30 3 H36 Q41 3 41 8 V14 M41 30 V36 Q41 41 36 41 H30 M14 41 H8 Q3 41 3 36 V30" strokeWidth={5} />
            <path d="M10 22 H34" strokeWidth={4} />
          </g>
        </svg>
        {t('scan.button')}
      </Button>
      {open && (
        <Scanner
          onClose={() => setOpen(false)}
          onToken={({ token }) => {
            // Offline: the scanner stays open and tries the code again after 3 s.
            if (!send(token)) return;
            play('scan');
            setOpen(false);
          }}
        />
      )}
    </>
  );
}
