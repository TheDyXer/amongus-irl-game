import { useEffect, useState } from 'react';
import { ApiError, nextPairPoll, pairStart } from '../api/http';
import { reconnect, useNow, useServer } from '../api/state';
import type { PairStatus, View } from '../api/types';
import { CrewBot } from '../components/CrewBot';
import { useT } from '../i18n';
import { codeKey } from './gm/logic';
import './pairing.css';

function liveCode(code: string | null, expiresAt: number | null, at: number): string | null {
  return code && (expiresAt === null || expiresAt > at) ? code : null;
}

/** i18n key of the server's reason for refusing /api/pair/start; null when it did not answer. */
export function refusal(err: unknown): string | null {
  return err instanceof ApiError ? codeKey(err.code) : null;
}

/** The unpaired screen: a huge code while a request is pending, otherwise "ask the GM". No inputs.
 * While it has no live code it re-POSTs /api/pair/start (paced by nextPairPoll). */
export default function Pairing({ view, startRefused }: {
  view: Extract<View, { kind: 'pairing' | 'hello' }> | null;
  /** The refusal of the page's first request, before there is a view. */
  startRefused: string | null;
}) {
  const t = useT();
  const at = useNow();
  const { connected } = useServer();
  const [local, setLocal] = useState<PairStatus | null>(null);
  const [offline, setOffline] = useState(false);
  const [pollRefused, setPollRefused] = useState<string | null>(null);
  const refused = view === null ? startRefused : pollRefused;

  const code = connected
    ? view?.kind === 'pairing' && view.status === 'pending'
      ? liveCode(view.code, view.expires_at, at)
      : null
    : local?.status === 'pending'
      ? liveCode(local.code, local.expires_at, at)
      : null;
  const needCode = view !== null && code === null;
  const anonymous = connected && view?.kind === 'hello';

  useEffect(() => {
    if (!needCode) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = () => {
      pairStart()
        .then(
          (status) => {
            if (!alive) return;
            setLocal(status);
            setOffline(false);
            setPollRefused(null);
            // The answer may have brought a new cookie, and the open socket still has the old one.
            if (anonymous || status.status !== 'closed') reconnect();
          },
          (err: unknown) => {
            if (!alive) return;
            setOffline(!(err instanceof ApiError));
            setPollRefused(refusal(err));
          },
        )
        .finally(() => {
          if (alive) timer = setTimeout(poll, nextPairPoll());
        });
    };
    timer = setTimeout(poll, nextPairPoll());
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [needCode, anonymous]);

  return (
    <main className="pair backdrop">
      <div className="pair-body">
        {code ? (
          <>
            <h1 className="pair-title outlined">{t('pairing.title')}</h1>
            <p className="pair-code">
              {[...code].map((letter, i) => (
                <span key={i} className="pair-letter">
                  {letter}
                </span>
              ))}
            </p>
            <ol className="pair-steps">
              <li>{t('pairing.step_console')}</li>
              <li>{t('pairing.step_screens')}</li>
              <li>{t('pairing.step_approve')}</li>
            </ol>
          </>
        ) : refused ? (
          <>
            <h1 className="pair-title outlined">{t('pairing.title')}</h1>
            <p className="pair-hint">{t(refused)}</p>
          </>
        ) : view === null ? (
          <p className="pair-hint">{t('common.connecting')}</p>
        ) : (
          <>
            <div className="pair-crew">
              <CrewBot color="#F2D13A" shadow="#B8961A" size={160} />
            </div>
            <h1 className="pair-title outlined">{t('pairing.closed_title')}</h1>
            <p className="pair-text">{t('pairing.closed_text')}</p>
            <p className="pair-hint">{t(offline ? 'pairing.offline' : 'pairing.closed_hint')}</p>
          </>
        )}
      </div>
    </main>
  );
}
