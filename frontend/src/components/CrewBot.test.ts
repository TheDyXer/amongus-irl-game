import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { CrewBot } from './CrewBot';

const sheet = readFileSync(new URL('../../../design/mockups/Crew.dc.html', import.meta.url), 'utf8');
const [alive, dead, ghost] = sheet
  .replaceAll('{{c}}', '#E5484D')
  .replaceAll('{{s}}', '#A32A35')
  .match(/<svg[\s\S]*?<\/svg>/g)!;

/** Every shape inside the <svg>, as "tag attr=value …" with the attributes sorted. */
const shapes = (svg: string) =>
  [...svg.matchAll(/<(path|circle|rect|ellipse|g)\s([^>]*?)\/?>/g)].map(
    ([, tag, attrs]) => `${tag} ${[...attrs.matchAll(/[\w-]+="[^"]*"/g)].map(String).sort().join(' ')}`,
  );
const draw = (props: { ghost?: boolean; dead?: boolean }) =>
  renderToStaticMarkup(createElement(CrewBot, { color: '#E5484D', shadow: '#A32A35', ...props }));

describe('CrewBot', () => {
  it('draws the three robots of the mock-up sheet', () => {
    assert.ok(shapes(alive).length > 10);
    assert.deepEqual(shapes(draw({})), shapes(alive));
    assert.deepEqual(shapes(draw({ dead: true })), shapes(dead));
    assert.deepEqual(shapes(draw({ ghost: true })), shapes(ghost));
  });

  it('makes only the ghost see-through', () => {
    assert.match(draw({ ghost: true }), /^<svg[^>]* opacity="0\.6"/);
    assert.doesNotMatch(draw({}), /^<svg[^>]* opacity=/);
  });

  it('lets dead win over ghost', () => {
    assert.equal(draw({ dead: true, ghost: true }), draw({ dead: true }));
  });
});
