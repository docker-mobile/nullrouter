// nullrouter dashboard service worker.
//
// Network-first with a runtime cache as the offline fallback. The /api/ guard
// in the fetch handler is load-bearing: the dashboard's API answers with
// Cache-Control: no-store by design, so this worker must never intercept,
// cache or serve /api/* -- otherwise it would silently defeat the API's own
// caching policy.

const CACHE_NAME = "nullrouter-dashboard-v1";

self.addEventListener("install", () => {
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const names = await caches.keys();
      await Promise.all(
        names
          .filter((name) => name !== CACHE_NAME)
          .map((name) => caches.delete(name)),
      );
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("fetch", (event) => {
  const request = event.request;

  if (request.method !== "GET") {
    return;
  }

  const url = new URL(request.url);
  if (url.origin !== self.location.origin) {
    return;
  }
  // Load-bearing: never intercept /api/* -- see the header note.
  if (url.pathname.startsWith("/api/")) {
    return;
  }

  event.respondWith(
    (async () => {
      try {
        const response = await fetch(request);
        if (response.ok && response.type === "basic") {
          const cache = await caches.open(CACHE_NAME);
          await cache.put(request, response.clone());
        }
        return response;
      } catch (error) {
        const cached = await caches.match(request);
        if (cached) {
          return cached;
        }
        throw error;
      }
    })(),
  );
});
