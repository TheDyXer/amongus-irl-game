import { useEffect } from 'react';
import { connect, useServer } from '../../../api/state';
import { CrewBot } from '../../../components/CrewBot';
import { Qr } from '../../../components/Qr';
import { useT } from '../../../i18n';
import { Splash } from '../../ComingSoon';
import { Sheet } from './Sheet';

const PER_PAGE = 4;
const two = (n: number) => String(n).padStart(2, '0');

/** /gm/print/badges: every badge, 8 × 10 cm, four to a page. */
export default function BadgeSheet() {
  const t = useT();
  const { view } = useServer();

  useEffect(() => {
    connect({ as: 'gm' });
  }, []);

  if (view?.kind !== 'gm') return <Splash title={t('gm.title')} text={t('common.connecting')} />;
  const { badges } = view.game;
  const pages = Array.from({ length: Math.ceil(badges.length / PER_PAGE) }, (_, i) => badges.slice(i * PER_PAGE, (i + 1) * PER_PAGE));
  return (
    <Sheet>
      {pages.map((page, i) => (
        <section key={page[0].number} className="print-page is-badges">
          <header className="print-head">
            <span className="print-cond">
              {t('common.app_name')} · {t('print.badges_range', { from: page[0].number, to: page[page.length - 1].number })}
            </span>
            <span>{t('print.badges_cut', { page: i + 1, pages: pages.length })}</span>
          </header>
          <div className="print-badges">
            {page.map((b) => (
              <article key={b.number} className="print-badge">
                <div className="print-badge-top print-cond">
                  <span>{t('common.app_name')}</span>
                  <span>{t('print.badge')}</span>
                </div>
                <div className="print-badge-id">
                  <CrewBot color="#ffffff" shadow="#d9dde3" size={44} />
                  <span className="font-splash">{two(b.number)}</span>
                </div>
                <Qr className="print-badge-qr" text={b.url} label={t('print.badge_qr', { n: two(b.number) })} />
                <p>{t('print.badge_note')}</p>
              </article>
            ))}
          </div>
        </section>
      ))}
    </Sheet>
  );
}
