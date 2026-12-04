const api = globalThis.browser ?? globalThis.chrome;
const host = 'org.corpusbrain.capture';
let queue = Promise.resolve();

function schedule(operation) {
  queue = queue.then(operation).catch(async () => {
    await api.action.setBadgeText({ text: '!' });
    await api.action.setTitle({ title: 'corpusbrain could not reach its local host' });
  });
}

async function showState(enabled) {
  await api.action.setBadgeText({ text: enabled ? 'ON' : '' });
  await api.action.setTitle({ title: enabled ? 'corpusbrain capture on' : 'corpusbrain capture off' });
}

async function sendVisit(visit, now) {
  const response = await api.runtime.sendNativeMessage(host, {
    id: visit.id,
    url: visit.url,
    title: visit.title,
    startedAt: visit.startedAt,
    dwellMs: Math.max(0, now - visit.startedAt),
    private: false,
  });
  if (!response?.ok) throw new Error('Local browser capture failed');
}

async function observe(timestamp, closedTabId) {
  const { enabled, visit } = await api.storage.session.get(['enabled', 'visit']);
  if (!enabled) return;
  const window = await api.windows.getLastFocused({ populate: true });
  const tab = window?.focused && !window.incognito
    ? window.tabs?.find((item) => item.active && item.id !== closedTabId)
    : undefined;
  const valid = tab && tab.incognito === false && /^https?:\/\//i.test(tab.url ?? '');
  if (valid && visit?.tabId === tab.id && visit.url === tab.url) {
    if (tab.title !== visit.title) {
      await api.storage.session.set({ visit: { ...visit, title: tab.title ?? '' } });
    }
    return;
  }
  const next = valid ? {
    id: crypto.randomUUID(),
    tabId: tab.id,
    url: tab.url,
    title: tab.title ?? '',
    startedAt: timestamp,
  } : null;
  await api.storage.session.set({ visit: next });
  if (visit) await sendVisit(visit, timestamp);
  await showState(true);
}

api.action.onClicked.addListener(() => schedule(async () => {
  const { enabled, visit } = await api.storage.session.get(['enabled', 'visit']);
  const next = !enabled;
  const now = Date.now();
  await api.storage.session.set({ enabled: next, visit: null });
  await showState(next);
  if (next) await observe(now);
  else if (visit) await sendVisit(visit, now);
}));

function observeSoon(closedTabId) {
  const now = Date.now();
  schedule(() => observe(now, closedTabId));
}

api.tabs.onActivated.addListener(() => observeSoon());
api.tabs.onUpdated.addListener((_, change, tab) => {
  if (tab.active && ('url' in change || 'title' in change)) observeSoon();
});
api.tabs.onRemoved.addListener((id) => observeSoon(id));
api.windows.onFocusChanged.addListener(() => observeSoon());
