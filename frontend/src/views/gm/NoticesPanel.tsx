import { send } from '../../api/state';
import type { Notice } from '../../api/types';
import { Panel } from '../../components/Panel';
import { useT } from '../../i18n';
import { ICON, Icon } from './icons';
import { codeKey } from './logic';
import { useSince } from './parts';

/** What the server wants the GM to know, newest first. */
export default function NoticesPanel({ notices }: { notices: Notice[] }) {
  const t = useT();
  const since = useSince();
  return (
    <Panel title={t('gm.notices')}>
      {notices.length === 0 ? (
        <p className="gm-empty">{t('gm.notices_empty')}</p>
      ) : (
        <ul className="gm-list">
          {[...notices].reverse().map((n) => (
            <li key={n.id} className={`notice is-${n.level}`}>
              <Icon d={n.level === 'warn' ? ICON.warn : ICON.info} />
              <div>
                <p>{t(codeKey(n.code), n.params)}</p>
                <p className="gm-meta">{since(n.at)}</p>
              </div>
              <button type="button" className="gm-icon-btn" aria-label={t('gm.dismiss')} onClick={() => send({ type: 'dismiss_notice', id: n.id })}>
                <Icon d={ICON.close} />
              </button>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
