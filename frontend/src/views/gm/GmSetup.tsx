import { useState, type FormEvent } from 'react';
import { ApiError, gmSetup } from '../../api/http';
import { Button } from '../../components/Button';
import { useT } from '../../i18n';
import { newPinProblem, normalizeToken, validToken } from './logic';
import { AuthPage, failureKey, FormError, PinField } from './parts';

/** First run: the one-time setup code from the server, and the new PIN twice. */
export default function GmSetup({ onDone, onPinExists }: { onDone: () => void; onPinExists: () => void }) {
  const t = useT();
  const [token, setToken] = useState('');
  const [pin, setPin] = useState('');
  const [again, setAgain] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    const wrong = validToken(token) ? newPinProblem(pin, again) : 'gm.token_invalid';
    setProblem(wrong);
    if (wrong) return;
    setBusy(true);
    gmSetup(pin, token)
      .then(onDone, (err: unknown) => {
        if (err instanceof ApiError && err.code === 'err.pin_exists') return onPinExists();
        setProblem(failureKey(err));
      })
      .finally(() => setBusy(false));
  };

  return (
    <AuthPage title={t('gm.setup_title')} note={t('gm.setup_note')}>
      <form className="gm-form" onSubmit={submit}>
        <label className="gm-stack">
          <span className="gm-label">{t('gm.token')}</span>
          <input
            className="gm-field is-mono"
            autoComplete="off"
            autoCapitalize="characters"
            spellCheck={false}
            autoFocus
            value={token}
            onChange={(e) => setToken(normalizeToken(e.target.value).slice(0, 8))}
            aria-describedby="token-note"
          />
        </label>
        <p id="token-note" className="gm-meta">
          {t('gm.token_note')}
        </p>
        <PinField label={t('gm.pin_new')} value={pin} onChange={setPin} />
        <PinField label={t('gm.pin_again')} value={again} onChange={setAgain} />
        <FormError text={problem && t(problem)} />
        <Button type="submit" tone="primary" size="l" disabled={busy}>
          {t('gm.setup_submit')}
        </Button>
      </form>
    </AuthPage>
  );
}
