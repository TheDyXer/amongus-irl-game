import { useEffect, useRef, useState } from 'react';
import { connect, send, useServer, useServerEvent } from '../../api/state';
import type { GmView } from '../../api/types';
import { Segmented } from '../../components/Segmented';
import { Slider } from '../../components/Slider';
import { Toggle } from '../../components/Toggle';
import { useT } from '../../i18n';
import { Splash } from '../ComingSoon';
import CamerasPanel from './CamerasPanel';
import GameSettingsPanel from './GameSettingsPanel';
import { ICON, Icon } from './icons';
import LivePanel, { GameChips, LobbyChips } from './LivePanel';
import { codeKey } from './logic';
import MoveTicket from './MoveTicket';
import NoticesPanel from './NoticesPanel';
import { isQuiet } from './parts';
import PhonesPanel from './PhonesPanel';
import PlayersPanel from './PlayersPanel';
import PrintPanel from './print/PrintPanel';
import ScreensPanel from './ScreensPanel';
import SecurityPanel from './SecurityPanel';

type Tab = 'setup' | 'live' | 'print' | 'settings';

const TABS: Record<Tab, { path: string; title: string }> = {
  setup: { path: '/gm', title: 'gm.nav_setup' },
  live: { path: '/gm/live', title: 'gm.nav_live' },
  print: { path: '/gm/print', title: 'gm.nav_print' },
  settings: { path: '/gm/settings', title: 'gm.nav_settings' },
};

/** The tab lives in the path so reloads and the back button keep it. */
function useTab(): [Tab, (tab: Tab) => void] {
  const [path, setPath] = useState(location.pathname);
  useEffect(() => {
    const sync = () => setPath(location.pathname);
    addEventListener('popstate', sync);
    return () => removeEventListener('popstate', sync);
  }, []);
  const go = (tab: Tab) => {
    const next = TABS[tab].path;
    if (next !== location.pathname) history.pushState(null, '', next);
    setPath(next);
  };
  const current = path.replace(/\/+$/, '');
  return [(Object.keys(TABS) as Tab[]).find((tab) => TABS[tab].path === current) ?? 'setup', go];
}

export default function Console({ onLogout }: { onLogout: () => Promise<void> }) {
  const t = useT();
  const { view } = useServer();
  const [tab, go] = useTab();

  useEffect(() => {
    connect({ as: 'gm' });
  }, []);

  if (view?.kind !== 'gm') return <Splash title={t('gm.title')} text={t('common.connecting')} />;
  return (
    <div className="gm">
      <Sections tab={tab} go={go} />
      <main className="gm-main">
        <Header view={view} tab={tab} />
        {tab === 'setup' && (
          <>
            <div className="gm-cols">
              {/* First where there is one column, the right one on a wide page: a screen that wants to pair waits. */}
              <div className="gm-col is-right">
                <ScreensPanel view={view} />
                <NoticesPanel notices={view.notices} />
              </div>
              <div className="gm-col">
                <CamerasPanel view={view} />
                <PhonesPanel view={view} />
              </div>
            </div>
            <div className="gm-cols">
              <PlayersPanel game={view.game} />
              <GameSettingsPanel game={view.game} />
            </div>
          </>
        )}
        {tab === 'live' && <LivePanel game={view.game} />}
        {tab === 'print' && <PrintPanel />}
        {tab === 'settings' && <SecurityPanel view={view} onLogout={onLogout} />}
      </main>
      <Settings view={view} />
      <Toasts />
      <MoveTicket game={view.game} />
    </div>
  );
}

/** The top of the sidebar. */
function Sections({ tab, go }: { tab: Tab; go: (tab: Tab) => void }) {
  const t = useT();
  return (
    <header className="gm-side">
      <div className="gm-brand">
        <span className="gm-brand-title">{t('gm.title')}</span>
        <span className="gm-brand-sub">
          <Icon d={ICON.lock} />
          {t('gm.unlocked')}
        </span>
      </div>
      <nav className="gm-nav" aria-label={t('gm.nav_label')}>
        <NavItem icon={ICON.setup} label={t('gm.nav_setup')} current={tab === 'setup'} onClick={() => go('setup')} />
        <NavItem icon={ICON.live} label={t('gm.nav_live')} current={tab === 'live'} onClick={() => go('live')} />
        <NavItem icon={ICON.print} label={t('gm.nav_print')} current={tab === 'print'} onClick={() => go('print')} />
        <NavItem icon={ICON.settings} label={t('gm.nav_settings')} current={tab === 'settings'} onClick={() => go('settings')} />
      </nav>
    </header>
  );
}

/** The bottom of the sidebar; on a phone the end of the page, so it comes after the panels. */
function Settings({ view }: { view: GmView }) {
  const t = useT();
  const s = view.settings;
  return (
    <aside className="gm-side-foot">
      <div className="gm-stack">
        <span className="gm-label">{t('common.language')}</span>
        <Segmented
          label={t('common.language')}
          value={s.lang}
          options={[
            { value: 'en', label: 'EN' },
            { value: 'hu', label: 'HU' },
          ]}
          onChange={(lang) => send({ type: 'set_settings', lang })}
        />
      </div>
      <Slider
        label={t('common.volume')}
        value={s.volume}
        format={(v) => `${v}%`}
        onChange={(volume) => send({ type: 'set_settings', volume })}
      />
      <Toggle label={t('gm.cams')} checked={s.cams_enabled} onChange={(on) => send({ type: 'set_settings', cams_enabled: on })} />
      <Toggle label={t('gm.torch_blink')} checked={s.torch_blink} onChange={(on) => send({ type: 'set_settings', torch_blink: on })} />
    </aside>
  );
}

function NavItem({ icon, label, current, onClick }: { icon: string; label: string; current: boolean; onClick: () => void }) {
  return (
    <button type="button" className="gm-nav-btn" aria-current={current ? 'page' : undefined} onClick={onClick}>
      <Icon d={icon} />
      <span className="gm-nav-text">{label}</span>
    </button>
  );
}

function Header({ view, tab }: { view: GmView; tab: Tab }) {
  const t = useT();
  const online = view.devices.filter((d) => d.online).length;
  const assigned = view.cams.filter((c) => c.phone !== null);
  const live = assigned.filter((c) => c.signal === 'live').length;
  const camTone = assigned.length === 0 ? 'neutral' : live === assigned.length ? 'ok' : live === 0 ? 'danger' : 'warn';
  const title = <h1 className="gm-head-title">{t(TABS[tab].title)}</h1>;
  if (tab === 'live') {
    return (
      <header className="gm-head">
        {title}
        <GameChips game={view.game} />
      </header>
    );
  }
  return (
    <header className="gm-head">
      {title}
      <span className="gm-chip is-mono">
        <Icon d={ICON.wifi} className="is-accent" />
        {view.server.address}
      </span>
      <span className="gm-chip">
        <span className={`gm-dot is-${online ? 'ok' : 'neutral'}`} />
        {t('gm.screens_online', { count: online })}
      </span>
      <span className="gm-chip">
        <span className={`gm-dot is-${camTone}`} />
        {assigned.length ? t('gm.cams_live', { live, count: assigned.length }) : t('gm.cams_none')}
      </span>
      {view.watching && (
        <span className="gm-chip">
          <span className="gm-lamp" />
          {t('gm.watching')}
        </span>
      )}
      <span className="gm-chip">
        {t(`gm.relay_${view.server.relay_mode}`)}
        <span className="gm-version">{t('gm.version', { version: view.server.version })}</span>
      </span>
      {tab === 'setup' && <LobbyChips game={view.game} />}
    </header>
  );
}

interface ToastItem {
  id: number;
  key: string;
  params?: Record<string, string>;
  alert: boolean;
}

let toastSeq = 0;

/** gm.toast.* events and rejected actions (err.*), newest last, each for 5 s; and, as long as it
 * lasts, that the connection is gone: no button does anything then. */
function Toasts() {
  const t = useT();
  const { lastError, connected } = useServer();
  const [items, setItems] = useState<ToastItem[]>([]);
  const seen = useRef(lastError);

  const push = (key: string, alert: boolean, params?: Record<string, string>) =>
    setItems((list) => [...list.slice(-3), { id: ++toastSeq, key, params, alert }]);
  const remove = (id: number) => setItems((list) => list.filter((item) => item.id !== id));

  useServerEvent((e) => {
    if (e.type === 'toast') push(e.code, false, e.params);
  });

  useEffect(() => {
    if (lastError === seen.current) return;
    seen.current = lastError;
    if (lastError && !isQuiet(lastError.ref)) push(codeKey(lastError.code), true);
  }, [lastError]);

  return (
    <div className="gm-toasts" role="status">
      {!connected && (
        <div className="gm-toast is-alert">
          <Icon d={ICON.warn} />
          <p>{t('common.reconnecting')}</p>
        </div>
      )}
      {items.map((item) => (
        <Toast key={item.id} item={item} onDone={() => remove(item.id)} />
      ))}
    </div>
  );
}

function Toast({ item, onDone }: { item: ToastItem; onDone: () => void }) {
  const t = useT();
  useEffect(() => {
    const id = setTimeout(onDone, 5000);
    return () => clearTimeout(id);
  }, []);
  return (
    <div className={`gm-toast${item.alert ? ' is-alert' : ''}`}>
      <Icon d={item.alert ? ICON.warn : ICON.info} />
      <p>{t(item.key, item.params)}</p>
      <button type="button" className="gm-icon-btn" aria-label={t('gm.dismiss')} onClick={onDone}>
        <Icon d={ICON.close} />
      </button>
    </div>
  );
}
