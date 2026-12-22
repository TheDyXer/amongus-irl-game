import { createElement, type ReactNode } from 'react';
import type { ScanOutcome, ScanResultEvent } from '../api/types';
import type { Params } from '../i18n/translate';

export type Found = { kind: 'b' | 't'; token: string };

/** The token of a printed code: a link to /b/<token> (badge) or /t/<token> (task spot) on any host. */
export function tokenFromQr(text: string): Found | null {
  const match = /^https?:\/\/[^/?#]+\/([bt])\/([a-z2-7]{16})(?:[?#]|$)/.exec(text);
  return match && { kind: match[1] as Found['kind'], token: match[2] };
}

const REPEAT_MS = 3000;
let last = { token: '', at: 0 };

/** False for the token of the last true answer, for 3 s: the camera sees one code many times. */
export function shouldSend(token: string, nowMs: number): boolean {
  if (token === last.token && nowMs - last.at < REPEAT_MS) return false;
  last = { token, at: nowMs };
  return true;
}

/** A translated text with its *marked* words in bold. */
export function bold(text: string): ReactNode[] {
  return text.split('*').map((part, i) => (i % 2 ? createElement('b', { key: i }, part) : part));
}

const RESULT_TEXTS: Record<ScanOutcome, { title: string; text: string }> = {
  kill: { title: 'scan.kill_title', text: 'scan.kill_text' },
  kill_cooldown: { title: 'scan.cooldown_title', text: 'scan.cooldown_text' },
  teammate: { title: 'scan.teammate_title', text: 'scan.teammate_text' },
  nothing: { title: 'scan.nothing_title', text: 'scan.nothing_text' },
  report: { title: 'scan.report_title', text: 'scan.report_text' },
  linked: { title: 'scan.linked_title', text: 'scan.linked_text' },
  badge_taken: { title: 'scan.taken_title', text: 'scan.taken_text' },
};

/** The two texts of a scan's answer, and what they name. */
export function resultTexts({ outcome, player, number }: ScanResultEvent): { title: string; text: string; params: Params } {
  return { ...RESULT_TEXTS[outcome], params: { name: player?.name ?? '', number: String(number ?? '').padStart(2, '0') } };
}
