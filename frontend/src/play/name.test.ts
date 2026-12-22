import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { problemField, validName } from './name';

describe('validName', () => {
  const good: [string, string][] = [
    ['a plain name', 'MAX'],
    ['accents and digits', 'Zoé 2'],
    ['the four signs', "a-_.'"],
    ['ten characters', 'abcdefghij'],
    ['another script', 'かな'],
    ['only an emoji', '🦊'],
    ['ten emoji, 20 UTF-16 units', '🦊'.repeat(10)],
    ['a flag of two regional indicators', '\u{1F1ED}\u{1F1FA}'],
    ['a family joined with U+200D', '\u{1F468}\u200D\u{1F469}\u200D\u{1F467}'],
    ['a joiner after an emoji selector', '\u2764\uFE0F\u200D\u{1F525}'],
    ['a skin tone', '\u{1F44D}\u{1F3FD}'],
    ['the first and last symbols of the blocks', '\u2300\u23FF\u2600\u27BF\u2B00\u2BFF\u{1F000}\u{1FAFF}'],
  ];
  for (const [what, name] of good) it(`accepts ${what}`, () => assert.equal(validName(name), name));

  const bad: [string, string][] = [
    ['nothing', ''],
    ['only spaces', '   '],
    ['no letter, digit or symbol', "-_.'"],
    ['11 characters', 'abcdefghijk'],
    ['11 code points with joiners', '\u{1F468}\u200D'.repeat(5) + '\u{1F468}'],
    ['a lone U+200D', '\u200D'],
    ['U+200D between letters', 'a\u200Db'],
    ['U+200D at the end', '\u{1F468}\u200D'],
    ['U+200D before a letter', '\u{1F468}\u200Da'],
    ['U+FE0F after a letter', 'a\uFE0F'],
    ['two U+FE0F', '\u2764\uFE0F\uFE0F'],
    ['a keycap', '1\uFE0F\u20E3'],
    ['the Braille blank', '\u2800'],
    ['the Braille blank in a name', 'a\u2800b'],
    ['a tag character', '\u{1F3F4}\u{E0067}'],
    ['a zero-width space', 'a\u200Bb'],
    ['a line break', 'a\nb'],
    ['another sign', 'a<b'],
    ['half an emoji', 'a\uD83E'],
    ['a symbol just past a block', '\u{1FB00}'],
  ];
  for (const [what, name] of bad) it(`refuses ${what}`, () => assert.equal(validName(name), null));

  it('refuses the four blank Hangul fillers', () => {
    for (const blank of ['\u115F', '\u1160', '\u3164', '\uFFA0']) assert.equal(validName(`a${blank}`), null);
  });

  it('refuses the two blank Egyptian letters', () => {
    for (const blank of ['\u{13441}', '\u{13442}']) assert.equal(validName(`a${blank}`), null);
  });

  it('trims', () => assert.equal(validName('  MAX '), 'MAX'));
});

it('puts a refusal next to its field', () => {
  assert.equal(problemField('err.bad_join_code'), 'code');
  assert.equal(problemField('err.name_taken'), 'name');
  assert.equal(problemField('err.name_invalid'), 'name');
  assert.equal(problemField('err.color_taken'), 'color');
  for (const code of ['err.lobby_full', 'err.game_running', 'err.rate_limited']) assert.equal(problemField(code), 'form');
});
