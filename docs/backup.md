# Encrypted backups

```
cortexos backup setup D:\cortexos-backups      # asks for a passphrase twice, then makes the first backup
cortexos backup status                         # folder, last backup, files there
cortexos backup now                            # one more, right away
cortexos backup verify                         # the newest one opens and every chunk checks out
cortexos backup restore <file> <new record>    # on any machine, with the passphrase
cortexos backup off                            # stop scheduling (files stay)
```

- **What's in it:** the whole record (an online SQLite snapshot), encrypted before it is written to the folder.
- **Encryption:** ChaCha20-Poly1305 in 1 MiB chunks. Each chunk's nonce carries its position, and the header and a last-chunk flag are authenticated, so a changed, reordered or cut-short file won't open.
- **Key:** PBKDF2-HMAC-SHA256 with 600,000 rounds and a random salt, from a passphrase of 12+ characters. The passphrase is never stored, so **if you lose it, no one can open the backups, including you.** This machine keeps the derived key sealed (DPAPI on Windows) so scheduled backups don't ask.
- **Schedule:** every 24 hours by default (`--every HOURS`), keeping the newest 7 (`--keep N`). It runs from the background recorder only when no game is in front and the PC isn't on battery. A backup of an 84 MB record takes under a second.
- **Where:** any folder outside the record folder: another drive, a NAS, or a cloud-synced folder (OneDrive, Dropbox, Google Drive). The files are encrypted, so a synced folder only ever sees ciphertext. The record itself still may not live in a synced folder.
- **Restore** writes a new record file, checks it with SQLite's `quick_check`, and never overwrites an existing file. Point cortexOS at it with `cortexos --record-path` or copy it over the record while cortexOS is closed.
- `CORTEXOS_BACKUP_PASSPHRASE` supplies the passphrase without a prompt (for scripts).
