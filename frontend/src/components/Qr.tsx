import { qrPath } from './qrPath';

export interface QrProps {
  text: string;
  /** What the code is for, read out by a screen reader. */
  label: string;
  className?: string;
}

/** The quiet zone a scanner needs round the code, in modules. */
const QUIET = 4;

export function Qr({ text, label, className }: QrProps) {
  const { path, size } = qrPath(text);
  const side = size + 2 * QUIET;
  return (
    <svg
      viewBox={`${-QUIET} ${-QUIET} ${side} ${side}`}
      className={className}
      role="img"
      aria-label={label}
      shapeRendering="crispEdges"
      data-testid="qr"
      data-text={text}
    >
      <rect x={-QUIET} y={-QUIET} width={side} height={side} fill="#fff" />
      <path d={path} fill="#000" />
    </svg>
  );
}
