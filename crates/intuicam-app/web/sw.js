// Keeps the app for the next visit: the page then starts from the browser's own storage,
// without the network. `intuicam-web-build finish` fills in the version and the files.
//
// A visit shows the version kept last; the browser looks for a new sw.js on every visit,
// and a new version is fetched whole and shown from the next visit on.
const cacheName = 'intuicam-{{version}}';
const files = ['{{files}}'];

self.addEventListener('install', (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(cacheName);
      const page = await fetch('./', { cache: 'no-cache' });
      const text = await page.clone().text();
      // the site may be changing over: page and files must be of one build
      if (!page.ok || !text.includes('{{version}}')) {
        await caches.delete(cacheName);
        throw new Error('the page is of another build');
      }
      await cache.put('./', page);
      await cache.addAll(files);
      await self.skipWaiting();
    })(),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      // the version before stays, for a page that is still open with it
      const old = (await caches.keys()).filter((k) => k.startsWith('intuicam-') && k !== cacheName);
      await Promise.all(old.slice(0, -1).map((k) => caches.delete(k)));
      await self.clients.claim();
    })(),
  );
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET' || !request.url.startsWith(self.registration.scope)) return;
  event.respondWith(
    (async () => {
      if (request.mode === 'navigate') {
        const page = await (await caches.open(cacheName)).match('./');
        return page ?? fetch(request);
      }
      return (await caches.match(request)) ?? fetch(request);
    })(),
  );
});
