// Shows the push messages of the game and brings the page back. It caches nothing.

const TEXTS = {
  en: {
    killed: ['You were killed', 'Open the game to see what you do now.'],
    meeting: ['Meeting called', 'Go to the meeting spot.'],
  },
  hu: {
    killed: ['Megöltek', 'Nyisd meg a játékot, hogy lásd, mi a dolgod most.'],
    meeting: ['Gyűlés kezdődik', 'Menj a gyűlés helyére.'],
  },
};

// A new version replaces the old one at once.
self.addEventListener('install', () => self.skipWaiting());

self.addEventListener('push', (event) => {
  const { title, body, lang } = textOf(event.data);
  // One notification for the game: a new message takes the place of the last one, with a new alert.
  event.waitUntil(self.registration.showNotification(title, { body, lang, tag: 'aui', renotify: true }));
});

// Never throws: the browser wants to see a notification for every message.
function textOf(data) {
  try {
    const message = data.json();
    const lang = message.lang === 'hu' ? 'hu' : 'en';
    const [title, body] = TEXTS[lang][message.t];
    return { title, body, lang };
  } catch {
    return { title: 'Sus House', body: 'Open the game.', lang: 'en' };
  }
}

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  event.waitUntil(openGame());
});

async function openGame() {
  const pages = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  const game = pages.find((page) => new URL(page.url).pathname === '/play');
  return game ? game.focus() : self.clients.openWindow('/play');
}
