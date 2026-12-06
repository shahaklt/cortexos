# Google Docs, Sheets and Slides

When this is on, cortexOS notices the Google documents you work on and saves their text in your
record, so search, `ask` and coding agents can use it. It's off until you turn it on.

## What it reads

- Only documents you had open. They're found in two ways: Google document URLs in your browser
  history, and window titles ending in "- Google Docs", "- Google Sheets" or "- Google Slides".
  The titles are matched by name in your Drive. Nothing else in your account is listed or read.
- A document is fetched again only when Google says it changed.
- Secrets (keys, tokens, passwords) are masked before anything is saved.
- Documents you own are saved in full as your writing (T1), one entry per version. Documents shared
  with you are saved as activity (a 2 KB excerpt).
- The only scope is `drive.readonly`. cortexOS never changes anything in Google.

## Set up (once per device)

1. In the Google Cloud console, create a project, enable the **Google Drive API**, and create an
   OAuth client of type **Desktop app**. While the consent screen is in "Testing", add yourself as
   a test user.
2. Give cortexOS the client. The secret is read from the environment for this one run and stored
   sealed (DPAPI on Windows):

   ```
   set CORTEXOS_GOOGLE_CLIENT_SECRET=...        (PowerShell: $env:CORTEXOS_GOOGLE_CLIENT_SECRET="...")
   cortexos --default-record --google-config 1234-abc.apps.googleusercontent.com
   ```
3. Turn it on and sign in. A browser window opens, and the answer comes back to a one-time listener
   on 127.0.0.1:

   ```
   cortexos --default-record --google-consent on
   cortexos --default-record --google-connect
   ```
4. Keep it running at idle priority. It checks every 5 minutes and makes no request when you
   haven't opened a Google document:

   ```
   cortexos --default-record --watch-google
   ```

   Or run one pass over the last hour: `--google-sync 60`. Check state with `--google-status`.

## Turn it off

`--google-disconnect` revokes the token at Google and deletes it. `--google-consent off` deletes
the token too. To stop syncing without disconnecting, pause the `google-docs` source:
`--capture-pause google-docs`.
