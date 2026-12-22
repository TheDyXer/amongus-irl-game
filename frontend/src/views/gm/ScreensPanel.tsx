import { useState } from 'react';
import { send, useNow } from '../../api/state';
import type { DeviceInfo, GmView, MaxFps, PendingPairing, ViewName } from '../../api/types';
import { Button } from '../../components/Button';
import { Panel } from '../../components/Panel';
import { Pill } from '../../components/Pill';
import { Segmented } from '../../components/Segmented';
import { Toggle } from '../../components/Toggle';
import { useT } from '../../i18n';
import { ICON, Icon, VIEW_ICON } from './icons';
import { mmss, sortPending } from './logic';
import { CommitInput, ConfirmButton, useSince } from './parts';

const VIEWS: ViewName[] = ['security', 'spectator', 'comms', 'emergency'];
const FPS: MaxFps[] = [5, 10, 15, 20, 30];
const WINDOW_S = 300;

export default function ScreensPanel({ view }: { view: GmView }) {
  const t = useT();
  const now = useNow();
  const left = (view.pairing_open_until ?? 0) - now;
  const open = left > 0;
  const actions = open ? (
    <>
      <Pill tone="accent">{t('gm.pairing_left', { time: mmss(left) })}</Pill>
      <Button tone="neutral" onClick={() => send({ type: 'set_pairing_open', open: false })}>
        {t('gm.pairing_close')}
      </Button>
    </>
  ) : (
    <Button tone="primary" onClick={() => send({ type: 'set_pairing_open', open: true, seconds: WINDOW_S })}>
      {t('gm.pairing_open')}
    </Button>
  );
  return (
    <Panel title={t('gm.screens')} subtitle={t('gm.screens_note')} actions={actions}>
      {view.devices.length === 0 ? (
        <p className="gm-empty">{t('gm.screens_empty')}</p>
      ) : (
        <ul className="gm-list">
          {view.devices.map((d) => (
            <Screen key={d.id} device={d} />
          ))}
        </ul>
      )}
      {open && view.pending.length === 0 && <p className="gm-empty">{t('gm.pairing_waiting', { address: view.server.address })}</p>}
      <p className="sr-only" role="status">
        {view.pending.length > 0 && t('gm.pending_title')}
      </p>
      {sortPending(view.pending).map((p) => (
        <Request key={p.code} request={p} />
      ))}
    </Panel>
  );
}

/** One line per screen as on the sheet; it opens to the controls. */
function Screen({ device: d }: { device: DeviceInfo }) {
  const t = useT();
  const since = useSince();
  const update = (change: { name?: string; view?: ViewName; max_fps?: MaxFps; low_motion?: boolean }) =>
    send({ type: 'update_device', device_id: d.id, ...change });
  return (
    <li>
      <details className={`screen${d.online ? '' : ' is-offline'}`}>
        <summary>
          <Icon d={VIEW_ICON[d.view]} />
          <span className="screen-main">
            <span className="screen-name">{d.name}</span>
            {d.low_motion && <span className="screen-mode">{t('gm.low_motion_fps', { fps: d.max_fps })}</span>}
          </span>
          <span className="screen-view">{t(`common.view_${d.view}`)}</span>
          <span className="screen-state">
            <span className={`gm-dot is-${d.online ? 'ok' : 'neutral'}`} />
            {t(d.online ? 'common.online' : 'common.offline')}
          </span>
          <Icon d={ICON.chevron} className="screen-chevron" />
        </summary>
        <div className="screen-edit">
          <p className="gm-meta">
            {d.address}
            {!d.online && d.last_seen_at !== null && ` · ${t('gm.seen', { ago: since(d.last_seen_at) })}`}
          </p>
          <label className="gm-field-row">
            <span className="gm-label">{t('gm.name')}</span>
            <CommitInput className="gm-field" required maxLength={24} value={d.name} onCommit={(name) => update({ name })} />
          </label>
          <label className="gm-field-row">
            <span className="gm-label">{t('gm.view')}</span>
            <select className="gm-field" value={d.view} onChange={(e) => update({ view: e.target.value as ViewName })}>
              {VIEWS.map((v) => (
                <option key={v} value={v}>
                  {t(`common.view_${v}`)}
                </option>
              ))}
            </select>
          </label>
          <div className="gm-stack">
            <span className="gm-label">{t('gm.max_fps')}</span>
            <Segmented
              label={t('gm.max_fps')}
              value={d.max_fps}
              options={FPS.map((value) => ({ value, label: value }))}
              onChange={(max_fps) => update({ max_fps })}
            />
          </div>
          <Toggle label={t('gm.low_motion')} checked={d.low_motion} onChange={(low_motion) => update({ low_motion })} />
          <div className="gm-actions">
            <ConfirmButton
              label={t('gm.revoke')}
              confirm={t('gm.revoke_confirm')}
              onConfirm={() => send({ type: 'revoke_device', device_id: d.id })}
            />
          </div>
        </div>
      </details>
      {d.address_changed && (
        <p className="gm-warn">
          <Icon d={ICON.warn} />
          {t('gm.address_changed', { address: d.address ?? '?' })}
        </p>
      )}
    </li>
  );
}

function Request({ request: p }: { request: PendingPairing }) {
  const t = useT();
  const since = useSince();
  const [name, setName] = useState('');
  return (
    <article className="pending" aria-label={t('gm.pending_label', { code: p.code })}>
      <div className="pending-head">
        <div className="gm-stack">
          <h3 className="pending-title">{t('gm.pending_title')}</h3>
          <p className="gm-meta">{t('gm.pending_note')}</p>
          <p className="gm-meta">{[p.hint, p.address, since(p.created_at)].filter(Boolean).join(' · ')}</p>
        </div>
        <span className="pending-code">{p.code}</span>
      </div>
      <label className="gm-field-row">
        <span className="gm-label">{t('gm.name_optional')}</span>
        <input className="gm-field" maxLength={24} autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <div className="pending-buttons">
        {VIEWS.map((view) => (
          <Button
            key={view}
            tone="neutral"
            onClick={() => send({ type: 'approve_pairing', code: p.code, view, name: name.trim() || null })}
          >
            {t(`gm.approve_${view}`)}
          </Button>
        ))}
        <Button tone="danger" className="pending-reject" onClick={() => send({ type: 'reject_pairing', code: p.code })}>
          {t('gm.reject')}
        </Button>
      </div>
    </article>
  );
}
