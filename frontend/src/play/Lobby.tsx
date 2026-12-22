import { useEffect, useState, type FormEvent } from 'react';
import { pushOffered } from '../api/player';
import { useServer } from '../api/state';
import type { Color, LobbyPlayer, PlayerView } from '../api/types';
import { Button, CrewBot, Pill } from '../components';
import { useT } from '../i18n';
import { COLOR_NAMES, COLORS } from '../theme/colors';
import { codeKey } from '../views/gm/logic';
import { quiet } from '../views/gm/parts';
import { ProblemText, ProfileFields, useShowProblem, type Problem } from './Join';
import { LeaveButton } from './Menu';
import { problemField, validName } from './name';
import { canPush, enablePush } from './push';
import ScanButton from './ScanButton';
import './play.css';

export default function Lobby({ view }: { view: PlayerView }) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const [noPush, setNoPush] = useState(false);
  const { me, phase } = view;
  if (phase.phase !== 'lobby') return null;

  if (editing) {
    const taken = COLOR_NAMES.filter((c) => c !== me.color && !phase.free_colors.includes(c));
    return <ProfileForm view={view} taken={taken} onDone={() => setEditing(false)} />;
  }
  return (
    <div className="play-page">
      <header className="play-me">
        <CrewBot color={COLORS[me.color].body} shadow={COLORS[me.color].shadow} size={56} />
        <div>
          <h1 className="play-name">{me.name}</h1>
          <Pill tone="accent">
            {me.badge === null ? t('play.in_lobby') : t('play.badge', { number: String(me.badge).padStart(2, '0') })}
          </Pill>
        </div>
      </header>
      {me.badge === null ? (
        <LinkBadge />
      ) : (
        <>
          <Players players={phase.players} max={phase.max_players} me={me.id} />
          {!me.push && !noPush && <PushCard onLater={() => setNoPush(true)} />}
        </>
      )}
      <div className="play-foot">
        <p className="play-text is-center">{t(me.badge === null ? 'play.starts_when' : 'play.waiting')}</p>
        <div className="play-actions">
          <Button tone="neutral" onClick={() => setEditing(true)}>
            {t('play.change_profile')}
          </Button>
          <LeaveButton />
        </div>
        <p className="play-own-code">
          <span className="play-label">{t('play.your_code')}</span> <span className="play-code">{me.short_code}</span>
        </p>
      </div>
    </div>
  );
}

function LinkBadge() {
  const t = useT();
  return (
    <section className="play-card play-link-badge">
      <svg viewBox="0 0 96 112" aria-hidden="true">
        <rect x={6} y={14} width={84} height={92} rx={12} fill="#e9eef6" stroke="#0b0e13" strokeWidth={6} />
        <rect x={36} y={4} width={24} height={16} rx={6} fill="#4e5a6c" stroke="#0b0e13" strokeWidth={5} />
        <path d="M22 34 H42 V54 H22 Z M54 34 H74 V54 H54 Z M22 66 H42 V86 H22 Z" fill="none" stroke="#0b0e13" strokeWidth={5} />
        <path
          d="M29 41 H35 V47 H29 Z M61 41 H67 V47 H61 Z M29 73 H35 V79 H29 Z M54 64 H62 V72 H54 Z M66 64 H74 V72 H66 Z M58 78 H66 V86 H58 Z"
          fill="#0b0e13"
        />
      </svg>
      <h2 className="play-h2">{t('play.scan_badge')}</h2>
      <p className="play-text">{t('play.scan_badge_text')}</p>
      <ScanButton className="play-main-btn" />
      <p className="play-small">{t('play.scan_badge_fallback')}</p>
    </section>
  );
}

function Players({ players, max, me }: { players: LobbyPlayer[]; max: number; me: string }) {
  const t = useT();
  const tag = (id: string, hasBadge: boolean) => {
    if (id === me) return <span className="play-tag is-you">{t('play.you')}</span>;
    if (hasBadge) return <span className="play-tag is-on">{t('play.badge_on')}</span>;
    return <span className="play-tag is-off">{t('play.badge_missing')}</span>;
  };
  return (
    <section className="play-card">
      <div className="play-between">
        <h2 className="play-h2">{t('play.players')}</h2>
        <span className="play-count is-accent">
          {players.length} / {max}
        </span>
      </div>
      <ul role="list" className="play-players">
        {players.map(({ player, has_badge }) => (
          <li key={player.id}>
            <CrewBot color={COLORS[player.color].body} shadow={COLORS[player.color].shadow} size={26} />
            <span>
              <span className="play-player">{player.name}</span>
              {tag(player.id, has_badge)}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** Offers web push where the browser and the server have it; iPhones have it not and see no card. */
function PushCard({ onLater }: { onLater: () => void }) {
  const t = useT();
  const [state, setState] = useState<'hidden' | 'offer' | 'asking' | 'failed'>('hidden');

  useEffect(() => {
    if (!canPush({ secure: window.isSecureContext, hasPushManager: 'PushManager' in window })) return;
    let mounted = true;
    void pushOffered().then((offered) => {
      if (mounted && offered) setState('offer');
    });
    return () => {
      mounted = false;
    };
  }, []);

  if (state === 'hidden') return null;
  const allow = async () => {
    setState('asking');
    // On success the next view has `me.push` and this card is gone.
    if (!(await enablePush())) setState('failed');
  };
  return (
    <section className="play-card">
      <div className="play-push">
        <svg viewBox="0 0 44 44" aria-hidden="true">
          <path
            d="M22 5 C13 5 10 12 10 20 L10 27 L6 33 H38 L34 27 L34 20 C34 12 31 5 22 5 Z"
            fill="#ffd400"
            stroke="#0b0e13"
            strokeWidth={4}
            strokeLinejoin="round"
          />
          <path d="M17 36 Q22 42 27 36" fill="none" stroke="#0b0e13" strokeWidth={4} strokeLinecap="round" />
        </svg>
        <div>
          <h2 className="play-h2">{t('play.push_title')}</h2>
          <p className="play-small">{t('play.push_text')}</p>
        </div>
      </div>
      <div role="alert">{state === 'failed' && <p className="play-problem">{t('play.push_failed')}</p>}</div>
      <div className="play-actions is-even">
        <Button tone="primary" disabled={state === 'asking'} onClick={() => void allow()}>
          {t('play.push_allow')}
        </Button>
        <Button tone="neutral" onClick={onLater}>
          {t('play.push_later')}
        </Button>
      </div>
    </section>
  );
}

function ProfileForm({ view: { me }, taken, onDone }: { view: PlayerView; taken: Color[]; onDone: () => void }) {
  const t = useT();
  const { send, lastError, connected } = useServer();
  const [name, setName] = useState(me.name);
  const [color, setColor] = useState<Color | null>(me.color);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [sent, setSent] = useState<{ ref: string; name: string; color: Color } | null>(null);
  const form = useShowProblem(problem);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (sent) return;
    const valid = validName(name);
    if (valid === null) return setProblem({ field: 'name', key: 'errors.name_invalid' });
    if (color === null) return setProblem({ field: 'color', key: 'play.color_missing' });
    if (valid === me.name && color === me.color) return onDone();
    const ref = send({ type: 'set_profile', name: valid, color });
    if (ref === null) return setProblem({ field: 'form', key: 'gm.offline' });
    setProblem(null);
    setSent({ ref, name: valid, color });
  };

  // The refusal shows in this form, not as a toast.
  useEffect(() => (sent ? quiet(sent.ref) : undefined), [sent]);

  useEffect(() => {
    if (!sent) return;
    if (me.name === sent.name && me.color === sent.color) return onDone();
    if (lastError?.ref === sent.ref) setProblem({ field: problemField(lastError.code), key: codeKey(lastError.code) });
    else if (!connected) setProblem({ field: 'form', key: 'gm.offline' });
    else return;
    setSent(null);
  }, [sent, me, lastError, connected]);

  return (
    <form ref={form} className="play-page" onSubmit={submit} noValidate>
      <h1 className="play-h2">{t('play.change_profile')}</h1>
      <ProfileFields name={name} onName={setName} color={color} onColor={setColor} taken={taken} problem={problem} />
      <div className="play-foot">
        <ProblemText problem={problem} field="form" />
        <Button type="submit" tone="primary" className="play-main-btn" disabled={sent !== null}>
          {t('common.save')}
        </Button>
        <Button tone="neutral" onClick={onDone}>
          {t('common.cancel')}
        </Button>
      </div>
    </form>
  );
}
