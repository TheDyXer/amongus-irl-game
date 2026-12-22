import './round.css';

/** A label over a big yellow clock. `role="timer"` keeps screen readers from reading every second. */
export function Countdown({ label, left }: { label: string; left: string }) {
  return (
    <>
      <span className="round-label">{label}</span>
      <span className="round-timer" role="timer">
        {left}
      </span>
    </>
  );
}
