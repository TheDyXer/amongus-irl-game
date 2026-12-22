import assert from 'node:assert/strict';
import { it } from 'node:test';
import type { SoundCue } from '../api/types';
import { play, setVolume, unlockAudio } from './index';

it('stays silent and never throws before unlock or without WebAudio', async () => {
  for (const name of ['open', 'close', 'static', 'paired'] as const) play(name);
  setVolume(40);
  setVolume(Number.NaN);
  await unlockAudio(); // Node has no AudioContext
  play('open');
});

// From here on the module has a (fake) audio context.
let oscillators = 0;
const param = { value: 0, setValueAtTime: () => undefined, exponentialRampToValueAtTime: () => undefined };
const node = () => ({ frequency: param, connect: (to: unknown) => to, start: () => undefined, stop: () => undefined });

it('clamps the volume to 0-100', async () => {
  const gains: number[] = [];
  const gain = { ...param, setTargetAtTime: (v: number) => gains.push(v) };
  class FakeAudioContext {
    state = 'running';
    currentTime = 0;
    createGain = () => ({ gain, connect: () => undefined });
    createOscillator = () => {
      oscillators++;
      return node();
    };
    createBiquadFilter = node;
  }
  Object.assign(globalThis, { AudioContext: FakeAudioContext });
  await unlockAudio();
  setVolume(-20);
  setVolume(250);
  assert.deepEqual(gains, [0, 1]);
});

it('has a sound for every cue of the server', () => {
  // A record, so that a new wire value does not type-check until it is here.
  const cues = { reveal: 1, alarm: 1, alert: 1, fixed: 1, vote: 1, vote_out: 1, victory: 1, defeat: 1 } satisfies Record<SoundCue, 1>;
  for (const name of [...(Object.keys(cues) as SoundCue[]), 'kill', 'scan'] as const) {
    const before = oscillators;
    play(name);
    assert.ok(oscillators > before, name);
  }
});
