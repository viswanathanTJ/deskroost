// Shows notifications while DeskRoost is closed. It keeps no files and answers no requests of the page.

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

self.addEventListener("push", (e) => {
  let m = {};
  try {
    m = e.data?.json() ?? {};
  } catch {
    // Browsers insist on a notification for every message.
  }
  e.waitUntil(
    self.registration.showNotification(`DeskRoost · ${m.title ?? "news"}`, {
      body: m.body ?? "Open DeskRoost to see it.",
      tag: `deskroost-${m.id ?? "news"}`,
      icon: "/icon-192.png",
      badge: "/badge-96.png",
      timestamp: Date.now(),
      data: { rule: m.rule ?? null, pc: m.pc ?? null, pane: m.pane ?? null },
    }),
  );
});

self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  const data = e.notification.data ?? {};
  e.waitUntil(
    (async () => {
      const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const page = pages.find((p) => p.visibilityState === "visible") ?? pages[0];
      if (page) {
        page.postMessage({ open: data });
        await page.focus();
        return;
      }
      const q = new URLSearchParams();
      for (const key of ["rule", "pc", "pane"]) if (data[key]) q.set(key, data[key]);
      await self.clients.openWindow(`/?${q}`);
    })(),
  );
});
