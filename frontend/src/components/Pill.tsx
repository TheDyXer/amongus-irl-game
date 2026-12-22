import type { ReactNode } from 'react';
import { cx } from './cx';

/** ok: green; warn: amber; danger: red; neutral: steel; accent: dark teal with an accent label. */
export type PillTone = 'ok' | 'warn' | 'danger' | 'neutral' | 'accent';

export interface PillProps {
  tone: PillTone;
  children: ReactNode;
  className?: string;
}

/** Short uppercase status label. */
export function Pill({ tone, children, className }: PillProps) {
  return <span className={cx('pill', `pill--${tone}`, className)}>{children}</span>;
}
