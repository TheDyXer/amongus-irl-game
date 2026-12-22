import { useEffect, useState, type FormEvent } from 'react';
import { send, useNow, useServer, useServerEvent } from '../../api/state';
import type { GmView } from '../../api/types';
import { Button } from '../../components/Button';
import { Panel } from '../../components/Panel';
import { Pill } from '../../components/Pill';
import { useT } from '../../i18n';
import { codeKey, mmss, newPinProblem } from './logic';
import { ConfirmButton, failureKey, FormError, PinField, quiet, useSince } from './parts';

/** The SETTINGS tab: the PIN, who is logged in, and failed logins. */
export default function SecurityPanel({ view, onLogout }: { view: GmView; onLogout: () => Promise<void> }) {
  return (
    <div className="gm-cols">
      <div className="gm-col">
        <Sessions view={view} onLogout={onLogout} />
        <Failures view={view} />
      </div>
      <div className="gm-col">
        <ChangePin />
      </div>
    </div>
  );
}

function Sessions({ view, onLogout }: { view: GmView; onLogout: () => Promise<void> }) {
  const t = useT();
  const since = useSince();
  const [problem, setProblem] = useState<string | null>(null);
  return (
    <Panel title={t('gm.sessions')} subtitle={t('gm.sessions_note')}>
      <ul className="gm-list">
        {view.sessions.map((s) => (
          <li key={s.id} className="gm-row">
            <div className="gm-row-main">
              <span className="gm-row-name">{s.hint}</span>
              <span className="gm-meta">
                {s.address}
                {!s.current && s.last_seen_at !== null && ` · ${t('gm.seen', { ago: since(s.last_seen_at) })}`}
              </span>
            </div>
            {s.current && <Pill tone="accent">{t('gm.this_device')}</Pill>}
          </li>
        ))}
      </ul>
      <div className="gm-actions">
        <Button tone="neutral" onClick={() => onLogout().catch((err: unknown) => setProblem(failureKey(err)))}>
          {t('gm.logout')}
        </Button>
        {view.sessions.length > 1 && (
          <ConfirmButton label={t('gm.logout_others')} confirm={t('gm.logout_others_confirm')} onConfirm={() => send({ type: 'logout_sessions' })} />
        )}
      </div>
      <FormError text={problem && t(problem)} />
    </Panel>
  );
}

function Failures({ view }: { view: GmView }) {
  const t = useT();
  const since = useSince();
  const now = useNow();
  const f = view.login_failures;
  const locked = (f.locked_until ?? 0) - now;
  return (
    <Panel title={t('gm.failures')} subtitle={t('gm.failures_note')}>
      {f.count === 0 ? (
        <p className="gm-empty">{t('gm.failures_none')}</p>
      ) : (
        <div className="gm-stack">
          <p className="gm-text">
            {t('gm.failures_count', { count: f.count })}
            {f.last_at !== null && ` · ${t('gm.failures_last', { ago: since(f.last_at) })}`}
          </p>
          <p className="gm-meta">{f.addresses.join(', ')}</p>
        </div>
      )}
      {locked > 0 && <p className="gm-warn">{t('gm.locked_left', { time: mmss(locked) })}</p>}
    </Panel>
  );
}

function ChangePin() {
  const t = useT();
  const { lastError, connected } = useServer();
  const [old, setOld] = useState('');
  const [next, setNext] = useState('');
  const [again, setAgain] = useState('');
  const [sent, setSent] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const wrong = newPinProblem(next, again);
    if (wrong) return setProblem(wrong);
    const ref = send({ type: 'change_pin', old, new: next });
    if (ref === null) return setProblem('gm.offline');
    setProblem(null);
    setSent(ref);
    setOld('');
    setNext('');
    setAgain('');
  };

  useEffect(() => (sent === null ? undefined : quiet(sent)), [sent]);

  useEffect(() => {
    if (sent === null) return;
    if (lastError?.ref === sent) setProblem(codeKey(lastError.code));
    else if (!connected) setProblem('gm.pin_unsure');
    else return;
    setSent(null);
  }, [sent, lastError, connected]);

  // The console shows the toast itself, also when this form is gone by then.
  useServerEvent((e) => {
    if (e.type === 'toast' && e.code === 'gm.toast.pin_changed') setSent(null);
  });

  return (
    <Panel title={t('gm.change_pin')} subtitle={t('gm.change_pin_note')}>
      <form className="gm-form" onSubmit={submit}>
        <PinField label={t('gm.pin_old')} value={old} onChange={setOld} />
        <PinField label={t('gm.pin_new')} value={next} onChange={setNext} />
        <PinField label={t('gm.pin_again')} value={again} onChange={setAgain} />
        <FormError text={problem && t(problem)} />
        <p className="gm-text" role="status">
          {sent && t('gm.pin_checking')}
        </p>
        <div className="gm-actions">
          <Button type="submit" tone="primary" disabled={old.length < 6 || sent !== null}>
            {t('gm.change_pin')}
          </Button>
        </div>
      </form>
    </Panel>
  );
}
