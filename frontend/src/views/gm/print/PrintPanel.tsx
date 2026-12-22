import { Panel } from '../../../components/Panel';
import { useT } from '../../../i18n';
import './print.css';

/** The PRINT SHEETS tab. Plain links in this tab: a second one would take over the console's socket. */
export default function PrintPanel() {
  const t = useT();
  return (
    <Panel title={t('gm.nav_print')} subtitle={t('print.paper')}>
      <ul className="gm-list">
        <li className="gm-row">
          <div className="gm-row-main">
            <span className="gm-row-name">{t('print.badges_title')}</span>
            <span className="gm-meta">{t('print.badges_about')}</span>
          </div>
          <a className="btn btn--primary print-link" href="/gm/print/badges">
            {t('print.open')}
          </a>
        </li>
        <li className="gm-row">
          <div className="gm-row-main">
            <span className="gm-row-name">{t('print.rules_title')}</span>
            <span className="gm-meta">{t('print.rules_about')}</span>
          </div>
          <a className="btn btn--primary print-link" href="/gm/print/rules">
            {t('print.open')}
          </a>
        </li>
      </ul>
    </Panel>
  );
}
