// The game's own robot, path for path from design/mockups/Crew.dc.html (viewBox 100 × 124).
const INK = '#0b0e13';
const LAMP = '#ffe27a';

export interface CrewBotProps {
  color: string;
  shadow: string;
  /** Width in px; the height follows the 100 × 124 drawing. */
  size?: number;
  /** See-through, with a halo and no feet. */
  ghost?: boolean;
  /** Switched off: lying on its side with X eyes (wins over `ghost`). */
  dead?: boolean;
}

/** Decorative: the caller shows the player's name as text. */
export function CrewBot({ color, shadow, size = 48, ghost = false, dead = false }: CrewBotProps) {
  const floating = ghost && !dead;
  const robot = (
    <>
      {dead ? (
        <path d="M50 20 L50 13 L58 8" stroke={INK} strokeWidth={5} strokeLinecap="round" strokeLinejoin="round" fill="none" />
      ) : (
        <path d="M50 20 L50 9" stroke={INK} strokeWidth={5} strokeLinecap="round" fill="none" />
      )}
      <circle cx={dead ? 61 : 50} cy={7} r={5} fill={shadow} stroke={INK} strokeWidth={4} />
      <rect x={7} y={34} width={12} height={16} rx={4} fill={shadow} stroke={INK} strokeWidth={5} />
      <rect x={81} y={34} width={12} height={16} rx={4} fill={shadow} stroke={INK} strokeWidth={5} />
      {!floating && (
        <>
          <rect x={29} y={100} width={17} height={18} rx={7} fill={shadow} stroke={INK} strokeWidth={5} />
          <rect x={54} y={100} width={17} height={18} rx={7} fill={shadow} stroke={INK} strokeWidth={5} />
        </>
      )}
      <rect x={12} y={70} width={14} height={26} rx={7} fill={color} stroke={INK} strokeWidth={5} />
      <rect x={74} y={70} width={14} height={26} rx={7} fill={color} stroke={INK} strokeWidth={5} />
      <rect x={24} y={62} width={52} height={44} rx={14} fill={color} />
      <path d="M24 92 H76 Q76 106 62 106 H38 Q24 106 24 92 Z" fill={shadow} />
      <rect x={24} y={62} width={52} height={44} rx={14} fill="none" stroke={INK} strokeWidth={6} />
      <circle cx={50} cy={81} r={6} fill={dead ? '#39424e' : LAMP} stroke={INK} strokeWidth={4} />
      <rect x={15} y={18} width={70} height={50} rx={20} fill={color} stroke={INK} strokeWidth={6} />
      <rect x={25} y={28} width={50} height={30} rx={12} fill="#14212e" stroke={INK} strokeWidth={4} />
      {dead ? (
        <path
          d="M35 38 L44 48 M44 38 L35 48 M56 38 L65 48 M65 38 L56 48"
          stroke="#8fa3b3"
          strokeWidth={3.5}
          strokeLinecap="round"
          fill="none"
        />
      ) : (
        <>
          <rect x={35} y={36} width={9} height={14} rx={4.5} fill="#b8ffea" />
          <rect x={56} y={36} width={9} height={14} rx={4.5} fill="#b8ffea" />
        </>
      )}
    </>
  );
  return (
    <svg
      viewBox="0 0 100 124"
      width={size}
      height={Math.round(size * 1.24)}
      overflow="visible"
      opacity={floating ? 0.6 : undefined}
      aria-hidden="true"
    >
      {dead ? (
        <>
          <path d="M54 4 L40 24 L50 24 L44 40 L62 18 L52 18 Z" fill={LAMP} stroke={INK} strokeWidth={4} strokeLinejoin="round" />
          <g transform="translate(50 82) rotate(90) scale(0.76) translate(-50 -62)">{robot}</g>
        </>
      ) : (
        robot
      )}
      {floating && (
        <>
          <ellipse cx={50} cy={7} rx={16} ry={4.5} fill="none" stroke={LAMP} strokeWidth={3.5} />
          <path d="M37 112 v6 M50 114 v6 M63 112 v6" stroke={color} strokeWidth={5} strokeLinecap="round" fill="none" />
        </>
      )}
    </svg>
  );
}
