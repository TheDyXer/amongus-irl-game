import { useEffect, useState, type InputHTMLAttributes, type MouseEvent, type ReactNode } from 'react';
import { ApiError } from '../../api/http';
import { useNow } from '../../api/state';
import { Button } from '../../components/Button';
import { OutlinedText } from '../../components/OutlinedText';
import { Panel } from '../../components/Panel';
import { useT } from '../../i18n';
import { ago, codeKey, pinInput } from './logic';
import './gm.css';

/** Formats a server epoch-ms timestamp as "12 s ago"; the caller re-renders every second. */
export function useSince(): (at: number) => string {
  const t = useT();
  const now = useNow();
  return (at) => {
    const a = ago(now - at);
    return t(a.key, { n: a.n });
  };
}

type CommitInputProps = Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange' | 'onBlur' | 'onKeyDown'> & {
  value: string;
  onCommit: (value: string) => void;
  normalize?: (value: string) => string;
};

/** A text field that saves on blur or Enter (Escape reverts) and shows the saved text until the
 * server echoes it, so the field doesn't flash back to the old value. */
export function CommitInput({ value, onCommit, normalize = (v) => v.trim(), ...rest }: CommitInputProps) {
  const [draft, setDraft] = useState<string | null>(null);
  const [sent, setSent] = useState<{ text: string; over: string } | null>(null);

  useEffect(() => {
    if (!sent) return;
    const id = setTimeout(() => setSent(null), 2000);
    return () => clearTimeout(id);
  }, [sent]);

  const commit = () => {
    if (draft === null) return;
    const next = normalize(draft);
    setDraft(null);
    if (next === value || (next === '' && rest.required)) return;
    setSent({ text: next, over: value });
    onCommit(next);
  };

  return (
    <input
      {...rest}
      value={draft ?? (sent && sent.over === value ? sent.text : value)}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === 'Enter') e.currentTarget.blur();
        else if (e.key === 'Escape') setDraft(null);
      }}
    />
  );
}

interface ConfirmButtonProps {
  label: string;
  confirm: string;
  /** Whom it is about, for a screen reader: in a list every button has the same text. */
  about?: string;
  disabled?: boolean;
  className?: string;
  onConfirm: () => void;
}

/** Asks once more before a destructive action; disarms after 4 s or when focus leaves. */
export function ConfirmButton({ label, confirm, about, disabled, className, onConfirm }: ConfirmButtonProps) {
  const [armed, setArmed] = useState(false);

  useEffect(() => {
    if (!armed) return;
    const id = setTimeout(() => setArmed(false), 4000);
    return () => clearTimeout(id);
  }, [armed]);

  const click = (e: MouseEvent) => {
    if (e.detail > 1) return; // the second half of a double click is no confirmation
    setArmed(!armed);
    if (armed) onConfirm();
  };

  const text = armed ? confirm : label;
  return (
    <Button
      tone="danger"
      className={className}
      disabled={disabled}
      aria-label={about && `${text}: ${about}`}
      aria-live="polite"
      onClick={click}
      onKeyDown={(e) => e.repeat && e.preventDefault()} // a held Enter is no confirmation either
      onBlur={() => setArmed(false)}
    >
      {text}
    </Button>
  );
}

const quietRefs = new Set<string>();

/** Keeps the error toast quiet for an action whose form shows its own error, until the returned
 * function is called (the form is gone or has its answer). */
export function quiet(ref: string): () => void {
  quietRefs.add(ref);
  return () => {
    quietRefs.delete(ref);
  };
}

export function isQuiet(ref: string | null): boolean {
  return ref !== null && quietRefs.has(ref);
}

/** i18n key for a failed HTTP call. */
export function failureKey(err: unknown): string {
  return err instanceof ApiError ? codeKey(err.code) : 'gm.offline';
}

/** A masked PIN field: digits only, at most 8. */
export function PinField({ label, value, onChange }: { label: string; value: string; onChange: (pin: string) => void }) {
  return (
    <label className="gm-stack">
      <span className="gm-label">{label}</span>
      <input
        className="gm-field is-mono"
        type="password"
        inputMode="numeric"
        autoComplete="one-time-code"
        value={value}
        onChange={(e) => onChange(pinInput(e.target.value))}
      />
    </label>
  );
}

/** An error under a form, announced when it appears. */
export function FormError({ text }: { text: string | null }) {
  return <div role="alert">{text && <p className="gm-field-error">{text}</p>}</div>;
}

/** The page around the login and the first setup. */
export function AuthPage({ title, note, children }: { title: string; note: string; children: ReactNode }) {
  const t = useT();
  return (
    <main className="gm-auth backdrop">
      <OutlinedText as="h1" className="gm-auth-title">
        {t('common.app_name')}
      </OutlinedText>
      <Panel title={title} subtitle={note}>
        {children}
      </Panel>
    </main>
  );
}
