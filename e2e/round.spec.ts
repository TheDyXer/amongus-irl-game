/**
 * Whole rounds in real browsers: the game master, a TV and five phones against the built server.
 *
 * Build first, from the root of the repository:
 *   npm --prefix frontend ci && npm --prefix frontend run build
 *   cargo build -p aui-server -j 2
 *   npm --prefix e2e ci            (add `npx --prefix e2e playwright install chromium` on a new machine)
 * Run:
 *   npm --prefix e2e test
 * The ports 18750 and 18751 must be free. AUI_E2E_DIR is where the data, the log and the traces go (default e2e/out).
 */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { chromium, expect, test as base, type Browser, type BrowserContextOptions, type Page } from '@playwright/test';
import { LAN, OUT, PUBLIC } from './server';

const PIN = '654321';
const NAMES = ['MAX', 'ZOE', 'EMMA', 'LEO', 'NOAH'];
const COLORS = ['red', 'blue', 'lime', 'pink', 'white'];
const PHONE = { baseURL: PUBLIC, viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true };

/** The page's own English text for a key like `gm.kick`, so that a new wording breaks no test. */
function t(key: string, params: Record<string, string> = {}): string {
  const [file, ...rest] = key.split('.');
  const texts = JSON.parse(readFileSync(join(import.meta.dirname, `../frontend/src/i18n/en/${file}.json`), 'utf8'));
  return texts[rest.join('.')].replace(/\{(\w+)\}/g, (_: string, name: string) => params[name]);
}

type Open = (options: BrowserContextOptions, from?: Browser) => Promise<Page>;

const test = base.extend<{ open: Open; gm: Page }>({
  /** A page in a browser profile of its own. */
  open: async ({ browser }, use) => {
    const pages: Page[] = [];
    const errors: string[] = [];
    await use(async (options, from = browser) => {
      const page = await (await from.newContext(options)).newPage();
      page.on('pageerror', (error) => errors.push(String(error)));
      pages.push(page);
      return page;
    });
    for (const page of pages) await page.context().close();
    expect(errors).toEqual([]);
  },
  /** The game master's Live tab: logged in, silent, an empty lobby. */
  gm: async ({ open }, use) => {
    const gm = await open({ baseURL: LAN, viewport: { width: 1440, height: 900 } });
    await gm.goto('/gm/live');
    const token = gm.getByLabel(t('gm.token'));
    const pin = gm.getByLabel(t('gm.pin'), { exact: true });
    await token.or(pin).waitFor();
    if (await token.isVisible()) {
      await token.fill(process.env.AUI_E2E_SETUP_TOKEN!);
      await gm.getByLabel(t('gm.pin_new')).fill(PIN);
      await gm.getByLabel(t('gm.pin_again')).fill(PIN);
      await gm.getByRole('button', { name: t('gm.setup_submit') }).click();
    } else {
      await pin.fill(PIN);
      await gm.getByRole('button', { name: t('common.ok') }).click();
    }
    await gm.getByRole('slider', { name: t('common.volume') }).fill('0');
    await expect.poll(async () => (await (await gm.request.get('/api/public')).json()).volume).toBe(0);

    await gm.getByRole('button', { name: t('gm.new_lobby') }).click();
    await gm.getByRole('button', { name: t('gm.new_lobby_confirm') }).click();
    await gm.getByRole('button', { name: t('gm.start_game') }).waitFor();
    for (const name of NAMES) {
      const kick = gm.getByRole('button', { name: `${t('gm.kick')}: ${name}` });
      if (!(await kick.isVisible())) continue;
      await kick.click();
      await gm.getByRole('button', { name: `${t('gm.kick_confirm')}: ${name}` }).click();
      await expect(kick).toBeHidden();
    }
    await use(gm);
  },
});

/** The address in a QR code. */
const qrText = async (page: Page) => (await page.getByTestId('qr').getAttribute('data-text'))!;

const joinUrl = async (gm: Page) => `/join?c=${await gm.locator('.live-code').innerText()}`;

async function joinGame(open: Open, url: string, i: number): Promise<Page> {
  const phone = await open(PHONE);
  await phone.goto(url);
  await phone.getByLabel(t('play.your_name')).fill(NAMES[i]);
  const color = phone.getByRole('radio', { name: t(`play.color_${COLORS[i]}`), exact: true });
  await phone.locator('label').filter({ has: color }).click();
  await phone.getByRole('button', { name: t('play.join'), exact: true }).click();
  await onScreen(phone, 'lobby');
  return phone;
}

const onScreen = (phone: Page, screen: string) => expect(phone.getByTestId(`screen-${screen}`)).toBeVisible();

/** Every badge's address, from the sheet that the game master prints. */
async function badgeUrls(gm: Page): Promise<string[]> {
  await gm.goto('/gm/print/badges');
  const codes = gm.getByTestId('qr');
  await expect(codes).toHaveCount(15);
  const urls = await codes.evaluateAll((all) => all.map((code) => code.getAttribute('data-text')!));
  await gm.goto('/gm/live');
  return urls;
}

/** Opens a badge's link, as the phone's own camera app does, and waits for the answer. */
async function scan(phone: Page, badge: string, outcome: string) {
  await phone.goto(badge);
  await expect(phone.locator(`.scan-result--${outcome}`)).toBeVisible();
}

/** Taps "less" until the setting is at `to`. */
async function lower(gm: Page, setting: string, to: number) {
  const name = t(setting);
  const row = gm.getByRole('group', { name, exact: true });
  const value = async () => parseInt(await row.locator('.live-value').innerText(), 10);
  for (let taps = 0; taps < 20 && (await value()) > to; taps++) {
    await row.getByRole('button', { name: t('gm.set_less', { name }), exact: true }).click({ delay: 60 }); // the server takes 20 messages a second
  }
  expect(await value()).toBe(to);
}

interface Round {
  /** By name. */
  phones: Record<string, Page>;
  badges: Record<string, string>;
  saboteur: string;
  crew: string[];
}

/** Five players with badges, short kill times, and the start. */
async function startRound(open: Open, gm: Page, url: string): Promise<Round> {
  const phones: Record<string, Page> = {};
  for (const [i, name] of NAMES.entries()) phones[name] = await joinGame(open, url, i);
  const urls = await badgeUrls(gm);
  const badges = Object.fromEntries(NAMES.map((name, i) => [name, urls[i]]));
  for (const name of NAMES) await scan(phones[name], badges[name], 'linked');

  await lower(gm, 'gm.set_kill_delay_min', 0);
  await lower(gm, 'gm.set_kill_delay_max', 0);
  await lower(gm, 'gm.set_kill_cooldown', 10);
  await gm.getByRole('button', { name: t('gm.start_game') }).click();
  for (const name of NAMES) await onScreen(phones[name], 'reveal');

  const saboteurs = gm.locator('.live-row').filter({ has: gm.locator('.live-role.is-saboteur') });
  await expect(saboteurs).toHaveCount(1);
  const saboteur = await saboteurs.locator('.live-name').innerText();
  const crew = NAMES.filter((name) => name !== saboteur);
  await onScreen(phones[saboteur], 'saboteur');
  for (const name of crew) await onScreen(phones[name], 'crew');
  return { phones, badges, saboteur, crew };
}

async function kill({ phones, badges, saboteur }: Round, victim: string) {
  await expect(phones[saboteur].getByText(t('round.kill_ready'), { exact: true })).toBeVisible();
  await phones[saboteur].goto(badges[victim]);
}

async function skipStage(gm: Page) {
  await gm.waitForTimeout(1100); // the console takes no tap in the first second of a stage
  await gm.getByRole('button', { name: t('gm.skip_stage') }).click();
}

test('a round that the crew wins', async ({ open, gm }) => {
  const tv = await open({ baseURL: LAN, viewport: { width: 1280, height: 720 } });
  await tv.goto('/');
  await gm.goto('/gm');
  await gm.getByRole('button', { name: t('gm.pairing_open') }).click();
  await gm.getByRole('button', { name: t('gm.approve_spectator'), exact: true }).click();
  await tv.getByRole('button', { name: t('common.tap_to_start') }).click();
  const url = await qrText(tv);
  expect(url).toMatch(`${PUBLIC}/join?c=`);

  const round = await startRound(open, gm, url);
  const { phones, badges, saboteur, crew } = round;
  const [victim, finder] = crew;
  await phones[finder].reload();
  await onScreen(phones[finder], 'crew');
  await kill(round, victim);
  await expect(phones[saboteur].locator('.scan-result--kill')).toBeVisible();
  await onScreen(phones[victim], 'killed');
  // At the same time: the TV shows it for 4 s.
  await Promise.all([
    expect(tv.getByRole('heading', { name: t('tv.body_found') })).toBeVisible(),
    scan(phones[finder], badges[victim], 'report'),
  ]);
  for (const name of NAMES) await onScreen(phones[name], 'meeting');

  await skipStage(gm);
  await expect(gm.getByText(t('gm.stage_discussion'), { exact: true })).toBeVisible();
  await skipStage(gm);
  for (const name of NAMES.filter((n) => n !== victim)) {
    const phone = phones[name];
    const card = name === saboteur ? 'meeting.vote_for_you' : 'meeting.vote_for';
    await phone.getByRole('button', { name: t(card, { name: saboteur }), exact: true }).click();
    await phone.waitForTimeout(400); // the page takes a quicker second tap for a double tap
    await phone.getByRole('button', { name: t('meeting.confirm_vote', { name: saboteur }), exact: true }).click();
  }

  for (const name of crew) await expect(phones[name].getByTestId('victory')).toBeVisible({ timeout: 25_000 });
  await expect(phones[saboteur].getByTestId('defeat')).toBeVisible();
  await expect(tv.getByRole('heading', { name: t('tv.crew_wins') })).toBeVisible();
});

test('undo brings a round back that kills have ended', async ({ open, gm }) => {
  const round = await startRound(open, gm, await joinUrl(gm));
  const { phones, saboteur, crew } = round;
  const [first, second, third, survivor] = crew;

  await kill(round, first);
  await phones[first].getByRole('button', { name: t('scan.killed_ok') }).click();
  await onScreen(phones[first], 'ghost');
  await kill(round, second);
  await onScreen(phones[second], 'killed');
  await kill(round, third);
  for (const name of crew) await expect(phones[name].getByTestId('defeat')).toBeVisible();
  await expect(phones[saboteur].getByTestId('victory')).toBeVisible();

  await gm.getByRole('button', { name: `${t('gm.undo_kill')}: ${third}` }).click();
  await gm.getByRole('button', { name: `${t('gm.undo_confirm')}: ${third}` }).click();
  await onScreen(phones[saboteur], 'saboteur');
  await onScreen(phones[third], 'crew');
  await onScreen(phones[survivor], 'crew');
  await onScreen(phones[first], 'ghost');
  await onScreen(phones[second], 'killed');

  await gm.getByRole('button', { name: `${t('gm.kick')}: ${second}` }).click();
  await gm.getByRole('button', { name: `${t('gm.kick_confirm')}: ${second}` }).click();
  await expect(phones[second].getByTestId('play.lost_player')).toBeVisible();
  await onScreen(phones[survivor], 'crew');
});

test('a player moves to another phone', async ({ open, gm }) => {
  const url = await joinUrl(gm);
  const old = await joinGame(open, url, 0);

  // Somebody else wants the same colour: the form offers a free one, and that one works.
  const other = await open(PHONE);
  await other.goto(url);
  await other.getByLabel(t('play.your_name')).fill(NAMES[1]);
  const red = t('play.color_red');
  await other.locator('label').filter({ has: other.getByRole('radio', { name: red, exact: true }) }).click();
  const join = other.getByRole('button', { name: t('play.join'), exact: true });
  await join.click();
  await expect(other.getByText(t('play.color_swapped'))).toBeVisible();
  await expect(other.getByRole('radio', { name: t('play.color_taken', { color: red }) })).toBeDisabled();
  await expect(other.getByRole('radio', { checked: true })).toBeEnabled();
  await join.click();
  await onScreen(other, 'lobby');

  await gm.getByRole('button', { name: `${t('gm.move_phone')}: ${NAMES[0]}` }).click();
  const link = await qrText(gm);
  const ticket = new URL(link).searchParams.get('m')!;

  const phone = await open(PHONE);
  await phone.goto(link);
  await onScreen(phone, 'lobby');
  await expect(phone.getByRole('heading', { name: NAMES[0] })).toBeVisible();
  await expect(phone).toHaveURL('/play');
  await expect(old).toHaveURL(/\/join(\?|$)/);
  await expect(old.getByTestId('play.lost_player')).toBeVisible();
  await expect(gm.getByTestId('qr')).toBeHidden(); // used: the window closes by itself

  // Used up: the new phone just goes on with its player, and one without a player is told why it cannot.
  await phone.goto(link);
  await onScreen(phone, 'lobby');
  await expect(phone.getByRole('heading', { name: NAMES[0] })).toBeVisible();
  const stranger = await open(PHONE);
  await stranger.goto(link);
  await expect(stranger.getByText(t('errors.bad_ticket'))).toBeVisible();
  for (const page of [phone, stranger]) expect(page.url()).not.toContain(ticket);
});

test('the scanner in the page links a badge', async ({ open, gm }) => {
  const url = await joinUrl(gm);

  // The camera's picture: the badge's code on white. A motion JPEG of one frame is a JPEG file.
  await gm.goto('/gm/print/badges');
  const code = await gm.getByTestId('qr').nth(6).evaluate((svg) => svg.outerHTML);
  const picture = await open({ viewport: { width: 640, height: 480 } });
  await picture.setContent(`<style>body{margin:0;background:#fff}svg{display:block;width:360px;margin:60px auto}</style>${code}`);
  const file = join(OUT, 'camera.mjpeg');
  await picture.screenshot({ type: 'jpeg', quality: 90, path: file });
  await gm.goto('/gm/live');

  const camera = await chromium.launch({
    args: [
      '--mute-audio',
      '--use-fake-device-for-media-stream',
      '--use-fake-ui-for-media-stream',
      `--use-file-for-fake-video-capture=${file}`,
    ],
  });
  try {
    const phone = await joinGame((options) => open(options, camera), url, 0);
    await phone.getByRole('button', { name: t('scan.button'), exact: true }).click();
    await expect(phone.locator('.scan-result--linked')).toBeVisible();
    await expect(gm.getByRole('combobox', { name: t('gm.badge_of', { name: NAMES[0] }) })).toHaveValue('7');
  } finally {
    await camera.close();
  }
});
