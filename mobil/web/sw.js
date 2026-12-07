// Lab Kilit Mobil (web) çevrimdışı önbelleği.
// Önce ağ denenir (yeni sürüm hemen gelsin); ağ yoksa son kaydedilen kopya kullanılır.
// Yalnızca bu sitenin dosyaları önbelleğe alınır. Anahtarlar burada değil, localStorage'dadır.
const CACHE = 'lab-kilit-mobil';

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));

self.addEventListener('fetch', (e) => {
  const req = e.request;
  if (req.method !== 'GET' || new URL(req.url).origin !== self.location.origin) return;
  e.respondWith(
    fetch(req)
      .then((res) => {
        if (res.ok) {
          const copy = res.clone();
          caches.open(CACHE).then((c) => c.put(req, copy));
        }
        return res;
      })
      .catch(() =>
        caches.match(req, { ignoreSearch: true }).then((hit) => hit || caches.match('index.html'))
      )
  );
});
