import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { expect, test } from 'vitest';

test('starts paused and records only foreground public tab dwell through the native host', async () => {
  const listeners = {};
  const event = (name) => ({ addListener: (listener) => { listeners[name] = listener; } });
  const session = {};
  const messages = [];
  const badges = [];
  let now = 1000;
  let id = 0;
  let tab = { id: 1, url: 'https://example.org/first', title: 'First', incognito: false, active: true };
  const api = {
    action: {
      onClicked: event('click'),
      setBadgeText: async ({ text }) => { badges.push(text); },
      setTitle: async () => {},
    },
    storage: { session: {
      get: async () => ({ ...session }),
      set: async (data) => { Object.assign(session, data); },
    } },
    runtime: { sendNativeMessage: async (host, message) => {
      messages.push({ host, ...message });
      return { ok: true };
    } },
    tabs: { onActivated: event('activate'), onUpdated: event('update'), onRemoved: event('remove') },
    windows: {
      onFocusChanged: event('focus'),
      getLastFocused: async () => ({ focused: true, incognito: tab.incognito, tabs: [tab] }),
    },
  };
  runInNewContext(readFileSync('browser-extension/background.js', 'utf8'), {
    chrome: api,
    Date: { now: () => now },
    crypto: { randomUUID: () => `fixture-${++id}` },
  });
  const dispatch = async (name, ...args) => {
    listeners[name](...args);
    await new Promise((resolve) => setImmediate(resolve));
  };

  await dispatch('activate');
  expect(session.visit).toBeUndefined();
  await dispatch('click');
  expect(badges.at(-1)).toBe('ON');
  now = 1650;
  tab = { ...tab, title: 'Updated title' };
  await dispatch('update', 1, { title: tab.title }, tab);
  now = 2000;
  tab = { ...tab, url: 'https://example.org/private', incognito: true };
  await dispatch('focus');
  expect(messages).toEqual([{
    host: 'org.corpusbrain.capture',
    id: 'fixture-1',
    url: 'https://example.org/first',
    title: 'Updated title',
    startedAt: 1000,
    dwellMs: 1000,
    private: false,
  }]);
  now = 2700;
  await dispatch('click');
  expect(badges.at(-1)).toBe('');
  expect(messages).toHaveLength(1);
});
