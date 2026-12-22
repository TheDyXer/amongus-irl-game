import assert from 'node:assert/strict';
import { it } from 'node:test';
import jsQR from 'jsqr';
import { qrPath } from './qrPath';

it('draws the same path for the same text and more modules for a longer one', () => {
  const short = qrPath('https://example.com/b/abc');
  assert.ok(short.path.length > 0);
  assert.deepEqual(qrPath('https://example.com/b/abc'), short);
  assert.ok(qrPath(`https://example.com/b/${'x'.repeat(200)}`).size > short.size);
});

it('draws a code that the scanner library reads back', () => {
  const text = 'https://example.com/join?c=ABCD';
  const { path, size } = qrPath(text);
  const [scale, quiet] = [4, 4];
  const side = (size + 2 * quiet) * scale;
  const pixels = new Uint8ClampedArray(side * side * 4).fill(255);
  for (const [, x, y] of path.matchAll(/M(\d+) (\d+)h1v1h-1z/g)) {
    for (let i = 0; i < scale * scale; i++) {
      const px = (Number(x) + quiet) * scale + (i % scale);
      const py = (Number(y) + quiet) * scale + Math.floor(i / scale);
      pixels.fill(0, (py * side + px) * 4, (py * side + px) * 4 + 3);
    }
  }
  assert.equal(jsQR(pixels, side, side)?.data, text);
});
