# Linking your devices

Keep one device always on, such as a desktop or a home server: that's the **hub**. Every other
device is a **spoke**. Spokes stream what they capture to the hub and get back everything else,
so each device ends up with the whole record: notes, documents, commands, browsing, agent logs
and Google docs from all of them. The hub also gets every device's app time, so app usage and
habits cover the person, not one machine.

There's no cloud and no relay. Devices talk directly, on your home network or over a private
network such as Tailscale, and only to devices you paired.

## Pair a device

On the hub, give the new device a name and get its code:

```
cortexos --default-record --device-name desktop        (once, optional: names this device)
cortexos --default-record --link-pair laptop
```

On the laptop, join with that code and the hub's address (LAN IP, hostname or Tailscale name):

```
cortexos --default-record --link-join cx1-XXXXX-XXXXX-... desktop.local
```

The code holds the link's secret. Treat it like a password and don't paste it anywhere else. It
only works for the device you named, and `--link-remove laptop` on the hub revokes it.

## Keep it running

- **Hub:** `cortexos --default-record --link-serve` (listens on port 47821, at idle priority). The
  first time, Windows asks whether to allow it on private networks; allow private only.
- **Spoke:** `cortexos --default-record --watch-link` syncs every 60 seconds. When the hub is out of
  reach (a laptop away from home), nothing is lost. The spoke's record is its outbox, and the next
  sync catches up.

`--link-list` shows links and when each last synced. `--link-sync` runs one pass now.

## What crosses, and how it's protected

- Entries (T1 and T2) travel exactly as stored. They were already secret-screened on the device
  that captured them. Moments travel as five-minute summaries with per-app time, never raw
  events. Screenshots don't travel.
- Each entry keeps the device it came from. The hub sets that from the authenticated link, not
  from what the spoke claims.
- Edits, tags and folder filings follow the entry to every device. An edit adds a version, so
  history is kept everywhere. Folders are matched by their name path and created where missing.
  A change made on one spoke reaches the hub, then the other spokes, and is never sent back.
- Deleting an entry on any device deletes it everywhere, and a deleted entry is never synced back.
  The same goes for retention clean-up and discarded time windows.
- Each session uses a fresh X25519 key exchange combined with the pairing secret, and both devices
  prove they hold the secret before anything else is sent. After that, every message is encrypted
  and authenticated (ChaCha20-Poly1305), so a device without the code can't connect, read or
  alter anything. Old sessions stay unreadable even if a code leaks later.

## Not yet

Saved views, spaces and settings stay on the device where they were made. Renaming or deleting
a folder doesn't travel; filings into it already did.
