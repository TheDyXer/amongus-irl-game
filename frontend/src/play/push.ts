import { request } from '../api/http';
import type { PushKey, PushSub } from '../api/types';

/** Whether this page can offer push messages: `isSecureContext`, and `'PushManager' in window`. */
export function canPush(env: { secure: boolean; hasPushManager: boolean }): boolean {
  return env.secure && env.hasPushManager;
}

/** The bytes of a base64url key. */
export function keyBytes(key: string): Uint8Array<ArrayBuffer> {
  const text = atob(key.replaceAll('-', '+').replaceAll('_', '/'));
  return Uint8Array.from(text, (char) => char.charCodeAt(0));
}

/**
 * Asks for permission and subscribes this browser. Call it from a tap: browsers want one for the question.
 * True when the server has the subscription; false when the player said no or something failed. It can be tried again.
 */
export async function enablePush(): Promise<boolean> {
  try {
    if ((await Notification.requestPermission()) !== 'granted') return false;
    await navigator.serviceWorker.register('/sw.js');
    const { pushManager } = await navigator.serviceWorker.ready;
    const { key } = await request<PushKey>('GET', '/api/push/key');
    // An old subscription may be for a key that the server no longer has; then subscribe() would fail.
    await (await pushManager.getSubscription())?.unsubscribe();
    const subscription = await pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBytes(key) });
    const { endpoint = '', keys = {} } = subscription.toJSON();
    const { p256dh = '', auth = '' } = keys;
    await request('POST', '/api/push/subscribe', { endpoint, p256dh, auth } satisfies PushSub);
    return true;
  } catch {
    return false;
  }
}
