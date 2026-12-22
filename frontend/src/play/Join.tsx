import { useEffect, useId, useRef, useState, type FormEvent } from 'react';
import { ApiError } from '../api/http';
import { join, relink } from '../api/player';
import type { Color, ColorTaken } from '../api/types';
import { Button, CrewBot, OutlinedText } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { COLOR_NAMES, COLORS } from '../theme/colors';
import { failureKey } from '../views/gm/parts';
import { afterColorTaken } from './colorTaken';
import { NAME_MAX, nameLength, problemField, validName, type ProblemField } from './name';
import './play.css';

/** What is wrong with a form, next to which field. */
export interface Problem {
  field: ProblemField;
  key: string;
}

const COLOR_KEYS: Record<Color, string> = {
  red: 'play.color_red',
  orange: 'play.color_orange',
  yellow: 'play.color_yellow',
  lime: 'play.color_lime',
  green: 'play.color_green',
  teal: 'play.color_teal',
  sky: 'play.color_sky',
  blue: 'play.color_blue',
  purple: 'play.color_purple',
  pink: 'play.color_pink',
  brown: 'play.color_brown',
  olive: 'play.color_olive',
  white: 'play.color_white',
  grey: 'play.color_grey',
  black: 'play.color_black',
};

/** `id` ties the text to its field (aria-describedby). */
export function ProblemText({ problem, field, id }: { problem: Problem | null; field: ProblemField; id?: string }) {
  const t = useT();
  return (
    <div role="alert">
      {problem?.field === field && (
        <p id={id} className="play-problem">
          {t(problem.key)}
        </p>
      )}
    </div>
  );
}

/** Name and colour, for joining and for a change in the lobby. */
export function ProfileFields(props: {
  name: string;
  onName: (name: string) => void;
  color: Color | null;
  onColor: (color: Color) => void;
  taken: readonly Color[];
  problem: Problem | null;
}) {
  const { name, onName, color, onColor, taken, problem } = props;
  const t = useT();
  const id = useId();
  const length = nameLength(name);
  return (
    <>
      <div className="play-card">
        <label htmlFor={`${id}name`} className="play-h2">
          {t('play.your_name')}
        </label>
        <input
          id={`${id}name`}
          className="play-field"
          type="text"
          autoComplete="off"
          spellCheck={false}
          value={name}
          aria-invalid={problem?.field === 'name'}
          aria-describedby={cx(`${id}hint`, problem?.field === 'name' && `${id}problem`)}
          onChange={(e) => onName(e.target.value)}
        />
        <div className="play-between">
          <span id={`${id}hint`} className="play-small">
            {t('play.name_hint', { max: NAME_MAX })}
          </span>
          <span className={cx('play-count', length > NAME_MAX && 'is-over')}>
            {length} / {NAME_MAX}
          </span>
        </div>
        <ProblemText problem={problem} field="name" id={`${id}problem`} />
      </div>
      <div className="play-card">
        <div className="play-between">
          <h2 id={`${id}color`} className="play-h2">
            {t('play.your_color')}
          </h2>
          {color && <span className="play-label">{t(COLOR_KEYS[color])}</span>}
        </div>
        <div
          className="play-swatches"
          role="radiogroup"
          aria-labelledby={`${id}color`}
          aria-invalid={problem?.field === 'color'}
          aria-describedby={cx(taken.length > 0 && `${id}taken`, problem?.field === 'color' && `${id}problem`) || undefined}
        >
          {COLOR_NAMES.map((c) => {
            const isTaken = taken.includes(c);
            return (
              <label key={c} className={cx('play-swatch', isTaken && 'is-taken')}>
                <input type="radio" name={`${id}color`} checked={c === color} disabled={isTaken} aria-disabled={isTaken} onChange={() => onColor(c)} />
                <CrewBot color={COLORS[c].body} shadow={COLORS[c].shadow} size={26} />
                {isTaken && (
                  <svg className="play-cross" viewBox="0 0 20 20" aria-hidden="true">
                    <path d="M4 4 L16 16 M16 4 L4 16" />
                  </svg>
                )}
                <span className="sr-only">{isTaken ? t('play.color_taken', { color: t(COLOR_KEYS[c]) }) : t(COLOR_KEYS[c])}</span>
              </label>
            );
          })}
        </div>
        {taken.length > 0 && (
          <p id={`${id}taken`} className="play-small">
            {t('play.colors_taken')}
          </p>
        )}
        <ProblemText problem={problem} field="color" id={`${id}problem`} />
      </div>
    </>
  );
}

/** Brings the field with the problem into view and the focus to it; of the colours, to the picked one or the first free one. */
export function useShowProblem(problem: Problem | null) {
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (!problem) return;
    const field = form.current?.querySelector<HTMLElement>('[aria-invalid="true"]');
    const color = field?.querySelector<HTMLElement>('input:checked:enabled') ?? field?.querySelector<HTMLElement>('input:enabled');
    (color ?? field)?.focus();
    field?.scrollIntoView({ block: 'center' });
  }, [problem]);
  return form;
}

function toProblem(err: unknown): Problem {
  return { field: err instanceof ApiError ? problemField(err.code) : 'form', key: failureKey(err) };
}

function AlertCard({ id, testId, text }: { id?: string; testId?: string; text: string | null }) {
  return (
    <div role="alert">
      {text && (
        <div className="play-card play-alert" data-testid={testId}>
          <svg viewBox="0 0 32 32" aria-hidden="true">
            <path d="M16 3 L30 28 H2 Z" fill="#ff3b30" stroke="#0b0e13" strokeWidth={3} strokeLinejoin="round" />
            <path d="M16 12 V20" stroke="#ffffff" strokeWidth={3.5} strokeLinecap="round" />
            <circle cx={16} cy={24.2} r={1.9} fill="#ffffff" />
          </svg>
          <p id={id}>{text}</p>
        </div>
      )}
    </div>
  );
}

interface JoinProps {
  code: string;
  /** The text at the top (`joinNotice`), or null. */
  notice: string | null;
  /** The player tries a form: `notice` is old news. */
  onTry: () => void;
  onJoined: (code: string) => void;
}

export default function Join({ code, notice, onTry, onJoined }: JoinProps) {
  const [back, setBack] = useState(false);
  return back ? (
    <Relink notice={notice} onTry={onTry} onNew={() => setBack(false)} onJoined={() => onJoined(code)} />
  ) : (
    <JoinForm code={code} notice={notice} onTry={onTry} onBack={() => setBack(true)} onJoined={onJoined} />
  );
}

function JoinForm({ code: known, notice, onTry, onBack, onJoined }: JoinProps & { onBack: () => void }) {
  const t = useT();
  const id = useId();
  const [code, setCode] = useState(known);
  const [askCode, setAskCode] = useState(known === '');
  const [name, setName] = useState('');
  // Without the right code nobody learns which colours are free; a random start makes two players rarely ask for the same.
  const [color, setColor] = useState<Color | null>(() => COLOR_NAMES[Math.floor(Math.random() * COLOR_NAMES.length)]);
  const [taken, setTaken] = useState<Color[]>([]);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  const form = useShowProblem(problem);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    onTry();
    const valid = validName(name);
    if (valid === null) return setProblem({ field: 'name', key: 'errors.name_invalid' });
    if (color === null) return setProblem({ field: 'color', key: 'play.color_missing' });
    setProblem(null);
    setBusy(true);
    try {
      await join({ code: code.trim(), name: valid, color });
      onJoined(code.trim());
    } catch (err) {
      const refused = toProblem(err);
      if (refused.field === 'code') setAskCode(true);
      if (err instanceof ApiError && err.code === 'err.color_taken') {
        const next = afterColorTaken((err.body as ColorTaken).free_colors);
        setTaken(next.taken);
        setColor(next.color);
        if (next.color) refused.key = 'play.color_swapped';
      }
      setProblem(refused);
      setBusy(false);
    }
  };

  return (
    <form ref={form} className="play-page" onSubmit={(e) => void submit(e)} noValidate>
      <OutlinedText as="h1" className="play-title">
        {t('play.join_title')}
      </OutlinedText>
      {notice && <AlertCard testId={notice} text={t(notice)} />}
      {askCode ? (
        <div className="play-card">
          <label htmlFor={`${id}code`} className="play-h2">
            {t('play.game_code')}
          </label>
          <input
            id={`${id}code`}
            className="play-field is-code"
            type="text"
            autoComplete="off"
            autoCapitalize="characters"
            spellCheck={false}
            maxLength={4}
            value={code}
            aria-invalid={problem?.field === 'code'}
            aria-describedby={cx(`${id}hint`, problem?.field === 'code' && `${id}problem`)}
            onChange={(e) => setCode(e.target.value.toUpperCase())}
          />
          <p id={`${id}hint`} className="play-small">
            {t('play.game_code_hint')}
          </p>
          <ProblemText problem={problem} field="code" id={`${id}problem`} />
        </div>
      ) : (
        <p className="play-known-code">
          <span className="play-label">{t('play.game_code')}</span> <span className="play-code">{code}</span>
        </p>
      )}
      <ProfileFields name={name} onName={setName} color={color} onColor={setColor} taken={taken} problem={problem} />
      <div className="play-foot">
        <ProblemText problem={problem} field="form" />
        <Button type="submit" tone="primary" className="play-main-btn" disabled={busy}>
          {t('play.join')}
        </Button>
        <button type="button" className="play-link" onClick={onBack}>
          {t('play.already_playing_link')}
        </button>
      </div>
    </form>
  );
}

/** Goes on as the same player in this browser, with the player's own code. */
function Relink({ notice, onTry, onNew, onJoined }: Pick<JoinProps, 'notice' | 'onTry'> & { onNew: () => void; onJoined: () => void }) {
  const t = useT();
  const id = useId();
  const [code, setCode] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    onTry();
    setProblem(null);
    setBusy(true);
    try {
      await relink({ short_code: code.trim() });
      onJoined();
    } catch (err) {
      setProblem(failureKey(err));
      setBusy(false);
      input.current?.focus();
    }
  };

  return (
    <form className="play-page" onSubmit={(e) => void submit(e)} noValidate>
      <OutlinedText as="h1" className="play-title">
        {t('play.already_playing')}
      </OutlinedText>
      {notice && <AlertCard testId={notice} text={t(notice)} />}
      <p className="play-text is-center">{t('play.relink_text')}</p>
      <div className="play-card">
        <label htmlFor={id} className="play-h2">
          {t('play.your_code')}
        </label>
        <input
          ref={input}
          id={id}
          className="play-field is-code"
          type="text"
          autoComplete="off"
          autoCapitalize="characters"
          spellCheck={false}
          maxLength={6}
          value={code}
          aria-invalid={problem !== null}
          aria-describedby={cx(`${id}hint`, problem !== null && `${id}problem`)}
          onChange={(e) => setCode(e.target.value.toUpperCase())}
        />
        <p id={`${id}hint`} className="play-small">
          {t('play.relink_hint')}
        </p>
      </div>
      <AlertCard id={`${id}problem`} text={problem && t(problem)} />
      <Button type="submit" tone="primary" className="play-main-btn" disabled={busy || code.trim().length < 6}>
        {t('play.continue')}
      </Button>
      <button type="button" className="play-link" onClick={onNew}>
        {t('play.new_player_link')}
      </button>
    </form>
  );
}
