import { useEffect, useId, useRef, useState } from 'react';
import { cx } from './cx';

const COMMIT_DELAY_MS = 200;
const ANSWER_WAIT_MS = 1500;

export interface SliderProps {
  label: string;
  value: number;
  /** Called once the thumb has rested for 200 ms, so a drag or a held arrow key never floods the socket. */
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  /** Visible and spoken value text, e.g. (v) => `${v}%`. */
  format?: (value: number) => string;
  disabled?: boolean;
  className?: string;
}

export function Slider({ label, value, onChange, min = 0, max = 100, step = 1, format = String, disabled, className }: SliderProps) {
  const id = useId();
  // The thumb follows the pointer until `value` changes (the server's answer replaces the draft)
  // or no answer comes: a refused or dropped change falls back to `value`.
  const [draft, setDraft] = useState<number | null>(null);
  useEffect(() => setDraft(null), [value]);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const shown = draft ?? value;
  const text = format(shown);

  return (
    <div className={cx('slider', className)}>
      <div className="slider__head">
        <label htmlFor={id} className="slider__label">
          {label}
        </label>
        <span className="slider__value" aria-hidden="true">
          {text}
        </span>
      </div>
      <input
        id={id}
        type="range"
        className="slider__input"
        min={min}
        max={max}
        step={step}
        value={shown}
        aria-valuetext={text}
        disabled={disabled}
        onChange={(event) => {
          const next = Number(event.currentTarget.value);
          setDraft(next);
          window.clearTimeout(timer.current);
          timer.current = window.setTimeout(() => {
            onChange(next);
            timer.current = window.setTimeout(() => setDraft(null), ANSWER_WAIT_MS);
          }, COMMIT_DELAY_MS);
        }}
      />
    </div>
  );
}
