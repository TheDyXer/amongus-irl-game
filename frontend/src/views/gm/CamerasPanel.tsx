import { useState } from 'react';
import { CamCanvas } from '../../api/cams';
import { send } from '../../api/state';
import type { CamSlot, GmView, KnownPhone } from '../../api/types';
import { Button } from '../../components/Button';
import { Panel } from '../../components/Panel';
import { Pill } from '../../components/Pill';
import { TvStatic } from '../../components/TvStatic';
import { useT } from '../../i18n';
import { ICON, Icon } from './icons';
import { camStatus, codeKey, torchKey } from './logic';
import { CommitInput, useSince } from './parts';
import { AddPhone } from './PhonesPanel';

export default function CamerasPanel({ view }: { view: GmView }) {
  const t = useT();
  const free = view.phones
    .filter((p) => p.slot === null)
    .sort((a, b) => Number(b.online) - Number(a.online) || (a.name || a.host).localeCompare(b.name || b.host));
  return (
    <Panel title={t('gm.cameras')} subtitle={t('gm.cameras_note')}>
      <div className="cam-grid">
        {view.cams.map((cam) => (
          <CamCard key={cam.slot} cam={cam} free={free} />
        ))}
      </div>
    </Panel>
  );
}

function CamCard({ cam, free }: { cam: CamSlot; free: KnownPhone[] }) {
  const t = useT();
  const [picked, setPicked] = useState('');
  const status = camStatus(cam);
  const titleId = `cam-${cam.slot}-title`;
  const found: KnownPhone | undefined = free.find((p) => p.id === picked) ?? free[0];
  const phone = cam.phone ?? found;
  return (
    <article className="cam" aria-labelledby={titleId}>
      <div className="cam-top">
        <Thumb cam={cam} />
        <div className="cam-info">
          <div className="cam-head">
            <h3 id={titleId} className="cam-title">
              {t('monitor.cam', { n: cam.slot })}
            </h3>
            <Pill tone={status.tone}>{t(status.key)}</Pill>
          </div>
          <span className="cam-device">
            {!cam.phone && found && <span className="cam-pre">{t('gm.discovered')} </span>}
            {phone ? phone.name || t('gm.phone_unnamed') : t('gm.cam_no_phone')}
          </span>
          {phone && (
            <span className="cam-ip">
              {phone.host}
              <wbr />:{phone.port}
            </span>
          )}
        </div>
      </div>
      {cam.phone ? (
        <Assigned cam={cam} />
      ) : (
        <>
          {found && (
            <form
              className="gm-inline-form"
              onSubmit={(e) => {
                e.preventDefault();
                send({ type: 'assign_cam', slot: cam.slot, phone_id: found.id });
              }}
            >
              {free.length > 1 && (
                <label className="gm-field-row">
                  <span className="gm-label">{t('gm.phone')}</span>
                  <select className="gm-field" value={found.id} onChange={(e) => setPicked(e.target.value)}>
                    {free.map((p) => (
                      <option key={p.id} value={p.id}>
                        {t(p.online ? 'gm.phone_option' : 'gm.phone_option_offline', { name: p.name || p.host, host: p.host })}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <Button type="submit" tone="primary">
                {t('gm.assign')}
              </Button>
            </form>
          )}
          <AddPhone slot={cam.slot} />
        </>
      )}
    </article>
  );
}

function Thumb({ cam }: { cam: CamSlot }) {
  const t = useT();
  const feed = cam.phone !== null && (cam.signal === 'live' || cam.signal === 'lost');
  return (
    <div className={`cam-thumb${cam.phone ? '' : ' is-empty'}`}>
      {feed ? (
        <>
          <CamCanvas slot={cam.slot} gen={cam.gen} fps={5} as="gm" />
          {cam.signal === 'lost' ? (
            <>
              <TvStatic />
              <span className="cam-lost">{t('monitor.signal_lost')}</span>
            </>
          ) : (
            <>
              <span className="cam-scan" />
              <span className="cam-rec">
                <span className="cam-rec-dot" />
                {t('gm.rec')}
              </span>
            </>
          )}
        </>
      ) : (
        <Icon d={ICON.camera} />
      )}
    </div>
  );
}

function Assigned({ cam }: { cam: CamSlot }) {
  const t = useT();
  const since = useSince();
  const { slot, battery } = cam;
  const torch = torchKey(cam);
  // An unknown light state has to stay repairable, whatever the last probe said.
  const torchWorks = cam.torch_state === 'unknown' || (cam.torch !== 'pro_required' && cam.torch !== 'unsupported');
  return (
    <>
      <ul className="cam-facts">
        {cam.error_code && (
          <li className="is-warn" role={cam.link === 'busy' ? 'alert' : undefined}>
            {t(codeKey(cam.error_code))}
          </li>
        )}
        <li>
          {battery ? t(battery.charging ? 'gm.battery_charging' : 'gm.battery', { level: battery.level }) : t('gm.battery_unknown')}
        </li>
        {cam.link !== 'disabled' && (
          <li className={cam.signal === 'live' ? undefined : 'is-warn'}>
            {cam.signal === 'live'
              ? t('gm.fps', { fps: cam.fps.toFixed(1) })
              : cam.last_frame_at !== null
                ? t('gm.last_frame', { ago: since(cam.last_frame_at) })
                : t('gm.no_frames')}
          </li>
        )}
        <li className={`is-${torch.tone}`}>
          {t(torch.key)}
          {cam.torch === 'ready' && cam.torch_state !== 'unknown' && ` · ${t(cam.torch_state === 'on' ? 'common.on' : 'common.off')}`}
        </li>
      </ul>
      <div className="gm-actions">
        <Button
          tone="neutral"
          aria-label={t('gm.torch_test_label', { n: slot })}
          disabled={!torchWorks}
          onClick={() => send({ type: 'test_torch', slot })}
        >
          {t('gm.torch_test')}
        </Button>
        <Button
          tone="neutral"
          aria-label={t('gm.torch_fix_label', { n: slot })}
          disabled={!torchWorks}
          onClick={() => send({ type: 'torch_fix', slot })}
        >
          {t('gm.torch_fix')}
        </Button>
        <Button tone="neutral" onClick={() => send({ type: 'unassign_cam', slot })}>
          {t('gm.unassign')}
        </Button>
      </div>
      <label className="gm-field-row">
        <span className="gm-label">{t('gm.room_plate')}</span>
        <CommitInput
          className="gm-field is-plate"
          value={cam.room}
          maxLength={16}
          normalize={(v) => v.trim().toUpperCase()}
          onCommit={(room) => send({ type: 'set_room', slot, room })}
        />
      </label>
    </>
  );
}
