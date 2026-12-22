import assert from 'node:assert/strict';
import { it } from 'node:test';
import { play, setVolume, unlockAudio } from './index';

it('stays silent and never throws before unlock or without WebAudio', async () => {
  for (const name of ['open', 'close', 'static', 'paired'] as const) play(name);
  setVolume(40);
  setVolume(Number.NaN);
  await unlockAudio(); // Node has no AudioContext
  play('open');
});

// Runs last: from here on the module has a (fake) audio context.
it('clamps the volume to 0-100', async () => {
  const gains: number[] = [];
  const gain = { value: 0, setTargetAtTime: (v: number) => gains.push(v) };
  class FakeAudioContext {
    state = 'running';
    currentTime = 0;
    createGain = () => ({ gain, connect: () => undefined });
  }
  Object.assign(globalThis, { AudioContext: FakeAudioContext });
  await unlockAudio();
  setVolume(-20);
  setVolume(250);
  assert.deepEqual(gains, [0, 1]);
});
