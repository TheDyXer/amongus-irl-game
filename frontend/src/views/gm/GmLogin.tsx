import { useState, type FormEvent } from 'react';
import { ApiError, gmLogin, gmStatus } from '../../api/http';
import { useNow } from '../../api/state';
import { Button } from '../../components/Button';
import { useT } from '../../i18n';
import { ICON, Icon } from './icons';
import { mmss, PIN_RE, pinInput } from './logic';
import { AuthPage, failureKey, FormError } from './parts';

const LOCK_MS = 5 * 60_000;

/** The PIN pad. The field takes a real keyboard; `inputMode="none"` keeps a phone's own keyboard away. */
export default function GmLogin({ onDone }: { onDone: () => void }) {
  const t = useT();
  const now = useNow();
  const [pin, setPin] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);

  // shortcut: before the first login this is the phone's own clock, so a wrong clock shows a wrong
  // countdown (never above 5 min, and it blocks nothing); send `now` in GmStatus if that matters.
  const lockLeft = lockedUntil === null ? 0 : Math.min(LOCK_MS, lockedUntil - now);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (busy || !PIN_RE.test(pin)) return;
    setBusy(true);
    setProblem(null);
    setLockedUntil(null);
    setPin('');
    gmLogin(pin)
      .then(onDone, async (err: unknown) => {
        setProblem(failureKey(err));
        if (err instanceof ApiError && err.code === 'err.login_locked') setLockedUntil((await gmStatus()).locked_until);
      })
      .catch(() => undefined)
      .finally(() => setBusy(false));
  };

  const digit = (d: string) => (
    <Button key={d} tone="neutral" size="l" onClick={() => setPin((p) => pinInput(p + d))}>
      {d}
    </Button>
  );

  return (
    <AuthPage title={t('gm.title')} note={t('gm.login_note')}>
      <form className="gm-form" onSubmit={submit}>
        <label className="gm-stack">
          <span className="gm-label">{t('gm.pin')}</span>
          <input
            className="gm-field is-mono is-pin"
            type="password"
            inputMode="none"
            autoComplete="one-time-code"
            autoFocus
            value={pin}
            onChange={(e) => setPin(pinInput(e.target.value))}
          />
        </label>
        <FormError text={problem && t(problem)} />
        {lockLeft > 0 && <p className="gm-warn">{t('gm.locked_left', { time: mmss(lockLeft) })}</p>}
        {/* A press keeps the focus in the field, so typing goes on working after it. */}
        <div className="gm-pad" onMouseDown={(e) => e.preventDefault()}>
          {[...'123456789'].map(digit)}
          <Button tone="neutral" size="l" aria-label={t('gm.backspace')} onClick={() => setPin((p) => p.slice(0, -1))}>
            <Icon d={ICON.backspace} />
          </Button>
          {digit('0')}
          <Button type="submit" tone="primary" size="l" disabled={busy || !PIN_RE.test(pin)}>
            {t('common.ok')}
          </Button>
        </div>
      </form>
    </AuthPage>
  );
}
