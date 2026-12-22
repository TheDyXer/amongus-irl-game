import type { ReactNode } from 'react';
import { Button } from '../../../components/Button';
import { useT } from '../../../i18n';
import './print.css';

/** A page to print: the white A4 pages, and on the screen a bar above them. */
export function Sheet({ children }: { children: ReactNode }) {
  const t = useT();
  return (
    <main className="print-doc">
      <div className="print-bar">
        <a className="btn btn--neutral print-link" href="/gm/print">
          {t('common.back')}
        </a>
        <p>{t('print.paper')}</p>
        <Button tone="primary" onClick={() => window.print()}>
          {t('print.print')}
        </Button>
      </div>
      {children}
    </main>
  );
}
