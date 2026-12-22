import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { inflateSync } from 'node:zlib';
import type { RelayMode, ViewName } from '../api/types';
import type { Soon } from '../views/ComingSoon';
import { hasGlyphsOutsideLatin1 } from '../theme/glyphs';
import { codeKey } from '../views/gm/logic';
import { setLang, t } from './index';
import { catalog, translate } from './translate';

const text = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');
const load = (lang: string, file: string): Record<string, string> => JSON.parse(text(`./${lang}/${file}`));
const files = readdirSync(new URL('./en', import.meta.url));
const slots = (s: string) => [...s.matchAll(/\{\w+\}/g)].map(String).sort();

describe('parity', () => {
  it('has the same files in en and hu', () => {
    assert.deepEqual(readdirSync(new URL('./hu', import.meta.url)), files);
  });

  for (const file of files) {
    it(`${file} has the same keys and placeholders in en and hu`, () => {
      const [en, hu] = [load('en', file), load('hu', file)];
      assert.deepEqual(Object.keys(hu).sort(), Object.keys(en).sort());
      for (const key of Object.keys(en)) assert.deepEqual(slots(hu[key]), slots(en[key]), key);
    });
  }
});

describe('translate', () => {
  const catalogs = {
    en: catalog({ common: { x: 'Hi {name}', only_en: 'English', n_one: '{count} room', n_other: '{count} rooms' } }),
    hu: catalog({ common: { x: 'Szia {name}', n_one: '{count} szoba (egy)', n_other: '{count} szoba (több)' } }),
  };

  it('interpolation: fills {name} and leaves unknown slots alone', () => {
    assert.equal(translate(catalogs, 'hu', 'common.x', { name: 'A' }), 'Szia A');
    assert.equal(translate(catalogs, 'en', 'common.x', { other: 1 }), 'Hi {name}');
  });

  it('plurals: picks key_one / key_other by count', () => {
    assert.equal(translate(catalogs, 'en', 'common.n', { count: 1 }), '1 room');
    assert.equal(translate(catalogs, 'en', 'common.n', { count: 0 }), '0 rooms');
    assert.equal(translate(catalogs, 'hu', 'common.n', { count: 1 }), '1 szoba (egy)');
    assert.equal(translate(catalogs, 'hu', 'common.n', { count: 5 }), '5 szoba (több)');
  });

  it('fallback: hu, then en, then the key itself', () => {
    assert.equal(translate(catalogs, 'hu', 'common.only_en'), 'English');
    assert.equal(translate(catalogs, 'hu', 'common.nowhere'), 'common.nowhere');
  });

  it('follows setLang', () => {
    assert.equal(t('common.yes'), 'Yes');
    setLang('hu');
    assert.equal(t('common.yes'), 'Igen');
    setLang('en');
  });
});

describe('keys in the code', () => {
  const src = new URL('../', import.meta.url);
  const sources = readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((f) => /\.tsx?$/.test(f) && !f.endsWith('.test.ts'));

  it('has a text for every quoted key', () => {
    const known = new Set(files.flatMap((f) => Object.keys(load('en', f)).map((key) => `${f.slice(0, -5)}.${key}`)));
    const quoted = sources.flatMap((f) => [...text(`../${f.replaceAll('\\', '/')}`).matchAll(/'((?:common|errors|gm|monitor|pairing|play|scan|round|meeting|station|tv|game|print)\.[a-z0-9_.]+)'/g)]);
    const missing = quoted.map((m) => m[1]).filter((key) => !known.has(key) && !known.has(`${key}_other`));
    assert.ok(quoted.length > 0);
    assert.deepEqual([...new Set(missing)], []);
  });

  it('has a text for every value of a key built from a template', () => {
    // errors.* is built from server codes, tested below. Records, so that a new wire value does not type-check until it is here.
    const views = Object.keys({ security: 1, spectator: 1, comms: 1, emergency: 1 } satisfies Record<ViewName, 1>);
    const relays = Object.keys({ real: 1, fake: 1, off: 1 } satisfies Record<RelayMode, 1>);
    const soon = Object.keys({ player: 1, badge: 1, task: 1, missing: 1 } satisfies Record<Soon, 1>);
    const values: Record<string, string[]> = {
      'common.view_': views,
      'gm.approve_': views,
      'gm.relay_': relays,
      'pairing.soon_': soon,
    };
    const used = sources.flatMap((f) => [...text(`../${f.replaceAll('\\', '/')}`).matchAll(/`((?:common|gm|monitor|pairing|play|scan|round|meeting|station|tv|game|print)\.[a-z0-9_.]*)\$\{/g)]);
    assert.deepEqual([...new Set(used.map((m) => m[1]))].sort(), Object.keys(values).sort());
    for (const lang of ['en', 'hu']) {
      for (const [prefix, names] of Object.entries(values)) {
        const [ns, start] = prefix.split('.');
        for (const name of names) assert.ok(load(lang, `${ns}.json`)[start + name], `${lang} ${prefix}${name}`);
      }
    }
  });
});

describe('server codes', () => {
  for (const [file, number, least] of [['CONTRACT.md', 12, 27], ['CONTRACT-PHASE2.md', 4, 28]] as const) {
    it(`has a text for every code of ${file} section ${number}`, () => {
      const section = text(`../../../docs/${file}`).split(`\n## ${number}.`)[1].split('\n## ')[0];
      const codes = [...new Set(section.match(/\b(err|gm\.notice|gm\.toast)\.[a-z_]+/g))];
      assert.ok(codes.length >= least);
      for (const code of codes) assert.notEqual(t(codeKey(code)), codeKey(code), code);
    });
  }
});

/** The characters a .woff file can draw (cmap format 4, which every font here has). */
function fontChars(font: string, weight: number): Set<string> {
  const chars = new Set<string>();
  for (const subset of ['latin', 'latin-ext']) {
    const woff = readFileSync(
      new URL(`../../node_modules/@fontsource/${font}/files/${font}-${subset}-${weight}-normal.woff`, import.meta.url),
    );
    for (let entry = 44; entry < 44 + woff.readUInt16BE(12) * 20; entry += 20) {
      if (woff.toString('latin1', entry, entry + 4) !== 'cmap') continue;
      const [offset, packed, size] = [4, 8, 12].map((at) => woff.readUInt32BE(entry + at));
      const raw = woff.subarray(offset, offset + packed);
      const cmap = packed < size ? inflateSync(raw) : raw;
      for (let i = 0; i < cmap.readUInt16BE(2); i++) {
        const table = cmap.readUInt32BE(8 + i * 8);
        if (cmap.readUInt16BE(table) !== 4) continue;
        const segX2 = cmap.readUInt16BE(table + 6);
        for (let seg = 0; seg < segX2; seg += 2) {
          const end = cmap.readUInt16BE(table + 14 + seg);
          for (let c = cmap.readUInt16BE(table + 16 + segX2 + seg); c <= end && c < 0xffff; c++) chars.add(String.fromCharCode(c));
        }
      }
    }
  }
  return chars;
}

describe('glyphs', () => {
  it('hasGlyphsOutsideLatin1 flags ő and ű only', () => {
    assert.equal(hasGlyphsOutsideLatin1('ő'), true);
    assert.equal(hasGlyphsOutsideLatin1('ű'), true);
    assert.equal(hasGlyphsOutsideLatin1('é'), false);
  });

  // Lilita One has no ő/ű: tokens.css and OutlinedText send those strings to Luckiest Guy.
  for (const [font, weight] of [['luckiest-guy', 400], ['barlow', 500], ['barlow-condensed', 800], ['vt323', 400]] as const) {
    it(`${font} can draw every en and hu text`, () => {
      const chars = fontChars(font, weight);
      const used = new Set(['en', 'hu'].flatMap((lang) => files.flatMap((file) => Object.values(load(lang, file)))).join(''));
      assert.deepEqual([...used].filter((c) => !chars.has(c)), []);
    });
  }
});
