// Weight files declare each subset with its unicode-range, so browsers fetch latin-ext only when a
// string needs it (the per-subset files lack unicode-range and would shadow each other).
import '@fontsource/barlow/500.css';
import '@fontsource/barlow/700.css';
import '@fontsource/barlow-condensed/600.css';
import '@fontsource/barlow-condensed/800.css';
import '@fontsource/lilita-one/400.css';
import '@fontsource/luckiest-guy/400.css';
import '@fontsource/vt323/400.css';

const CONSOLE_FONTS = ['500 1em Barlow', '700 1em Barlow', '800 1em "Barlow Condensed"', '1em "Lilita One"', '1em VT323'];

/** Resolves when the GM console's fonts are here, or after 1.5 s: the system font is much wider, so
 * a console painted with it jumps when they arrive. Never rejects. */
export function consoleFonts(): Promise<unknown> {
  const loaded = Promise.allSettled(CONSOLE_FONTS.map((font) => document.fonts.load(font)));
  return Promise.race([loaded, new Promise((done) => setTimeout(done, 1500))]);
}
