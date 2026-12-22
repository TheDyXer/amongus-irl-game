// The rule of the server's valid_name (docs/CONTRACT-PHASE2.md §8.1). Four Hangul fillers and two Egyptian blanks count as letters but draw as nothing.
const LETTER = '(?![\\u115F\\u1160\\u3164\\uFFA0\\u{13441}\\u{13442}])[\\p{Alphabetic}\\p{N}]';
const SYMBOL = '[\\u2300-\\u23FF\\u2600-\\u27BF\\u2B00-\\u2BFF\\u{1F000}-\\u{1FAFF}]';
/** U+FE0F only after a symbol, U+200D only between two. */
const EMOJI = `${SYMBOL}\\uFE0F?(?:\\u200D${SYMBOL}\\uFE0F?)*`;
const NAME = new RegExp(`^(?:${EMOJI}|${LETTER}|[ \\-_.'])+$`, 'u');
const VISIBLE = new RegExp(`${SYMBOL}|${LETTER}`, 'u');

export const NAME_MAX = 10;

/** Characters as the server counts them: code points, not UTF-16 units. */
export function nameLength(raw: string): number {
  return [...raw.trim()].length;
}

/** The trimmed name, or null when the server would refuse it. */
export function validName(raw: string): string | null {
  const name = raw.trim();
  return nameLength(name) <= NAME_MAX && NAME.test(name) && VISIBLE.test(name) ? name : null;
}

export type ProblemField = 'code' | 'name' | 'color' | 'form';

/** The field of the join or profile form that a refusal belongs to. */
export function problemField(code: string): ProblemField {
  switch (code) {
    case 'err.bad_join_code':
      return 'code';
    case 'err.name_invalid':
    case 'err.name_taken':
      return 'name';
    case 'err.color_taken':
      return 'color';
    default:
      return 'form';
  }
}
