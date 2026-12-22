import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from 'react';
import { reconnect, useServer } from '../api/state';
import type { MeetingPhase, PlayerView, PublicPlayer } from '../api/types';
import { Button, CrewBot, OutlinedText } from '../components';
import { useT } from '../i18n';
import { paint, voteAgainKey, voteForKey, voteHintKey, voteOpen } from './meetingRules';

/** A player's robot and name, with the tags under the name. */
export function Who({ player, dead, children }: { player: PublicPlayer; dead: boolean; children: ReactNode }) {
  return (
    <>
      <CrewBot {...paint(player.color)} size={36} dead={dead} />
      <span className="meet-whois">
        <span className="meet-name">{player.name}</span>{' '}
        <span id={`meet-tags-${player.id}`} className="meet-tags">
          {children}
        </span>
      </span>
    </>
  );
}

/** For onKeyDown: a held Enter presses no button of the form a second time. */
const noRepeat = (e: KeyboardEvent) => e.repeat && e.preventDefault();

interface ConfirmProps {
  question: string;
  label: string;
  /** The button that asked; it gets the focus back. */
  opener: HTMLElement;
  onConfirm: () => void;
  onCancel: () => void;
}

function Confirm({ question, label, opener, onConfirm, onCancel }: ConfirmProps) {
  const t = useT();
  const row = useRef<HTMLDivElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const shownAt = useRef(0);
  useEffect(() => {
    shownAt.current = performance.now();
    cancel.current?.focus({ preventScroll: true });
    row.current?.scrollIntoView({ block: 'nearest' }); // it may open below the end of the list
    return () => {
      // The focus was in this row and is lost with it; a focus that is elsewhere by now stays there.
      if (document.activeElement === document.body) opener.focus({ preventScroll: true });
    };
  }, [opener]);
  const confirm = (e: MouseEvent) => {
    // The second half of a double tap is no confirmation, also when the scroll put this button under it.
    if (e.detail > 1 || performance.now() - shownAt.current < 300) return;
    onConfirm();
  };
  return (
    <div ref={row} role="group" aria-label={question} className="meet-confirm">
      <Button tone="ok" aria-label={label} onClick={confirm} onKeyDown={noRepeat}>
        <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth={4} strokeLinecap="round" strokeLinejoin="round">
          <path d="M4.5 12.5 L9.5 17.5 L19.5 6.5" />
        </svg>
      </Button>
      <Button ref={cancel} tone="neutral" aria-label={t('meeting.cancel')} onClick={onCancel} onKeyDown={noRepeat}>
        <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth={4} strokeLinecap="round">
          <path d="M6 6 L18 18 M18 6 L6 18" />
        </svg>
      </Button>
    </div>
  );
}

function Reason({ phase }: { phase: MeetingPhase }) {
  const t = useT();
  const caller = phase.caller?.name ?? '';
  return (
    <p className="meet-reason">
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M8 16.5 L9.5 21 L12.2 21 L11.2 17.6 Z" fill="#c9d3e1" />
        <path d="M2.5 10 Q2.5 8.8 3.7 8.8 L6.5 8.8 L6.5 15.2 L3.7 15.2 Q2.5 15.2 2.5 14 Z" fill="#c9d3e1" />
        <path d="M6.5 8.8 L15 4.2 L15 19.8 L6.5 15.2 Z" fill="#ff3b30" stroke="#ff3b30" strokeWidth={1.6} strokeLinejoin="round" />
        <path d="M18 9 Q20.5 12 18 15 M20.5 6.2 Q24 12 20.5 17.8" stroke="#ff3b30" strokeWidth={2} strokeLinecap="round" fill="none" />
      </svg>
      {phase.reason === 'body' ? (
        <>
          <span>{t('meeting.body_by', { caller })}</span>
          <span aria-hidden="true" className="meet-dot" />
          <span>{t('meeting.body_dead', { body: phase.body?.name ?? '' })}</span>
        </>
      ) : (
        <span>{t(phase.reason === 'button' ? 'meeting.who_button' : 'meeting.who_gm', { caller })}</span>
      )}
    </p>
  );
}

export default function Vote({ view, phase, timer }: { view: PlayerView; phase: MeetingPhase; timer: ReactNode }) {
  const t = useT();
  const { send, connected, lastError } = useServer();
  /** What waits for the confirm tap; a null target is the skip. */
  const [picked, setPicked] = useState<{ target: string | null; opener: HTMLElement } | null>(null);
  /** The vote on its way to the server; until it is answered no other one can go out. */
  const [sending, setSending] = useState<{ target: string | null } | null>(null);
  const open = voteOpen(phase);
  const mine = phase.my_vote;
  const ready = open && !sending;
  const marked = mine ?? sending;
  const again = voteAgainKey(phase);
  // Who has voted keeps buttons that can hold the focus (aria-disabled); the dead have none.
  const barred = !open && !mine;

  useEffect(() => {
    if (connected) setSending(null); // the vote is in, it was refused, or the socket is back
  }, [connected, lastError, mine, phase.vote_again]);
  useEffect(() => {
    if (!sending) return;
    // No answer: the connection may be dead without a sign. The view of a new one tells whether the vote is in.
    const id = setTimeout(reconnect, 5000);
    return () => clearTimeout(id);
  }, [sending]);

  const pick = (target: string | null) => (e: MouseEvent<HTMLButtonElement>) => {
    if (ready) setPicked({ target, opener: e.currentTarget });
  };
  const confirmRow = (opener: HTMLElement, question: string, label: string) => (
    <Confirm
      question={question}
      label={label}
      opener={opener}
      onConfirm={() => {
        // Offline nothing was sent: the choice stays.
        if (!picked || send({ type: 'vote', target: picked.target }) === null) return;
        setSending({ target: picked.target });
        setPicked(null);
      }}
      onCancel={() => setPicked(null)}
    />
  );

  const asked = phase.players.find((p) => p.alive && p.player.id === picked?.target);
  let hint = t(voteHintKey(phase));
  if (ready && picked?.target === null) hint = t('meeting.ask_skip');
  if (ready && asked) hint = t('meeting.ask_vote', { name: asked.player.name });
  if (sending) hint = t('meeting.sending');
  if (!connected) hint = t('common.reconnecting');

  return (
    <div className="meet-screen">
      <header className="meet-head">
        <OutlinedText as="h1" className="meet-title">
          {t('meeting.vote_title')}
        </OutlinedText>
        <div className="meet-countdown">{timer}</div>
        <Reason phase={phase} />
      </header>
      {mine && (
        <div className="meet-voted">
          <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth={3.5} strokeLinecap="round" strokeLinejoin="round">
            <path d="M4.5 12.5 L9.5 17.5 L19.5 6.5" />
          </svg>
          <span>
            {mine.target === null
              ? t('meeting.you_skipped')
              : t('meeting.you_voted', { name: phase.players.find((p) => p.player.id === mine.target)?.player.name ?? '' })}
          </span>
        </div>
      )}
      {/* Always there: a screen reader announces only what changes inside it. */}
      <p role="status" className="meet-again">
        {again && t(again)}
      </p>
      <ul role="list" aria-label={t('meeting.players')} className="meet-list meet-grid">
        {phase.players.map(({ player, alive, voted }) => {
          const { id, name } = player;
          const asking = ready && alive && picked?.target === id;
          return (
            <li key={id} className={`meet-vcard${alive ? '' : ' is-dead'}${asking || marked?.target === id ? ' is-mine' : ''}`}>
              <button
                type="button"
                className="meet-pick"
                disabled={barred || !alive}
                aria-disabled={!ready || !alive}
                aria-label={t(voteForKey(id === view.me.id), { name })}
                aria-describedby={`meet-tags-${id}`}
                aria-pressed={asking}
                onClick={pick(id)}
                onKeyDown={noRepeat}
              >
                <Who player={player} dead={!alive}>
                  {id === view.me.id && <span className="meet-tag is-you">{t('meeting.you')}</span>}
                  {voted && <span className="meet-tag is-voted">{t('meeting.voted')}</span>}
                  {!alive && <span className="meet-tag is-dead">{t('meeting.dead')}</span>}
                </Who>
              </button>
              {asking && confirmRow(picked.opener, t('meeting.ask_vote', { name }), t('meeting.confirm_vote', { name }))}
            </li>
          );
        })}
      </ul>
      <p aria-live="polite" className="meet-note meet-center">
        {hint}
      </p>
      {ready && picked?.target === null && confirmRow(picked.opener, t('meeting.ask_skip'), t('meeting.confirm_skip'))}
      <Button
        tone="neutral"
        className={marked?.target === null ? 'meet-skip is-mine' : 'meet-skip'}
        disabled={barred}
        aria-disabled={!ready}
        onClick={pick(null)}
        onKeyDown={noRepeat}
      >
        {t('meeting.skip')}
      </Button>
    </div>
  );
}
