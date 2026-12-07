# Gist

A lightweight, keyboard-first, native email client for Arch Linux and Omarchy.
Rust handles mail (IMAP, SMTP, SQLite, AI calls) and Qt 6 / QML handles the
Wayland UI. Mail is cached locally, so reading and searching work offline;
changes you make offline are queued and pushed on the next sync.

## Features

- Unified Inbox, Starred, Sent, Archive and Trash across accounts, or one
  account at a time (`Ctrl+1…9`, `Ctrl+0` for all). Folders are matched to the
  server's own (Gmail `[Gmail]/All Mail`, Outlook "Deleted Items", and so on).
- The Inbox is split into Important (mail from people) and Other
  (newsletters, notifications and other automated mail, told apart by their
  `List-Id`, `List-Unsubscribe`, `Precedence` and `Auto-Submitted` headers).
  Sign-in alerts and codes stay in Important. The split can be turned off.
- Snooze (`h`): a conversation leaves the Inbox until later today, this
  evening, tomorrow, the weekend or next week, then comes back to the top,
  unread, with a notification. A reply brings it back sooner.
- Undo (`z`) for archive, delete, move and snooze: changes wait ten seconds
  before reaching the server. Sent mail waits a few seconds too (Undo send;
  5 s by default, up to 20 s or off).
- Command palette (`Ctrl+K`): every action by name, and mail from every folder.
- Real-time new mail over IMAP IDLE, with polling fallback for servers
  without IDLE.
- Read, star, archive and delete sync back to the server. Deleting from Trash
  removes the message permanently.
- Compose, reply and reply-all over SMTP, with proper `In-Reply-To` /
  `References` headers. Sent mail is saved to the server's Sent folder.
- HTML mail rendered natively (no browser engine). Everything passes an
  allowlist sanitizer: no scripts, style sheets, forms or event handlers.
  Inline (`cid:`) images show; remote images (usually tracking pixels) are
  blocked until you load them once or trust the sender. Tracking pixels
  (Mailchimp, SendGrid, HubSpot and 25 other services, and any invisible
  image) stay blocked even then; each message says which trackers it had.
  Mailing lists get an Unsubscribe link from their `List-Unsubscribe` header.
  `v` switches to the plain-text version.
- Attachments: open with the default app or save anywhere. Attach files from a
  picker or by drag and drop; forward a message with its attachments.
  `mailto:` links open the composer.
- AI ("get the gist"): bullet summaries, reply drafts in three tones, and
  questions about the open email. Works with Ollama locally or with Anthropic
  Claude, OpenAI (or any OpenAI-compatible server) and Google Gemini.
  Responses stream in as they are generated.
- AI apps (Claude Desktop, Claude Code, Cursor, …) can work with your mail
  through `gist-mcp`, an MCP server that comes with Gist. See
  [AI apps](#ai-apps-mcp).
- Passwords, OAuth tokens and API keys live in the Secret Service (GNOME
  Keyring, KWallet, KeePassXC), never in the database.
- Browser sign-in (OAuth2 + PKCE) for Gmail and Microsoft 365.
- Desktop notifications for new mail: all mail, important mail only, or off.
  Clicking a notification opens the message.
- Follows Omarchy accent colours and Hyprland corner rounding live.

## Install

Not on the AUR yet (see [Roadmap](#roadmap)). Until then, build and install
the package from a checkout:

```sh
git clone https://github.com/manish0467/Gist.git && cd Gist
bin/install   # builds, runs the tests, installs gist-mail with pacman
```

Run it as `gist-mail`.

## Build, test, install

```sh
bin/build     # Rust core (release) + Qt UI  ->  build/gist-mail
bin/test      # Rust unit tests + Qt UI tests (offscreen, in-memory keyring)
bin/test-live # sending, Sent and IDLE against a real mail server (needs podman or docker)
bin/install   # package this working tree with makepkg and install it
```

Requirements: `rust`, `qt6-base`, `qt6-declarative`, `qt6-wayland`, `openssl`,
`dbus`, and a running Secret Service provider (Omarchy ships gnome-keyring).

## Adding an account

Open Settings (the sliders button next to "Gist", or Ctrl+,) → Accounts →
Add account and pick a provider. Server settings are filled in for Gmail,
Outlook/Microsoft 365, Fastmail, iCloud and Yahoo. Choose "Other" for anything
else.

With two-factor sign-in on, most providers need an **app password** for
IMAP/SMTP. Create one in your provider's security settings and paste it as the
password.

### OAuth setup (optional browser sign-in)

Gist doesn't ship OAuth client IDs, so you register your own once:

- **Google:** in Google Cloud Console, create an OAuth client of type
  *Desktop app* and enable the Gmail API. Add yourself as a test user while
  the app is in testing mode. Enter the client ID and secret under
  Settings → Sign-in.
- **Microsoft:** in Microsoft Entra → App registrations, register an app with
  the *Mobile and desktop* redirect URI `http://localhost`. Add the delegated
  permissions `IMAP.AccessAsUser.All`, `SMTP.Send` and `offline_access`.
  Enter the application (client) ID under Settings → Sign-in.

You can also set `GIST_GOOGLE_CLIENT_ID`, `GIST_GOOGLE_CLIENT_SECRET` and
`GIST_MICROSOFT_CLIENT_ID` in the environment.

## AI setup

Settings → AI:

- **Ollama (default, private):** `ollama serve`, then `ollama pull llama3.2`
  (or any model you prefer). Nothing leaves your machine.
- **Anthropic / OpenAI / Gemini:** paste an API key (stored in the keyring)
  and pick a model. Defaults are `claude-opus-5-5`, `gpt-4o-mini` and
  `gemini-2.5-flash`. For OpenAI-compatible servers (LM Studio, vLLM,
  OpenRouter, …) change the server URL.

The open email is sent to the selected provider only when you ask for a
summary, draft or answer. Summaries are cached locally.

## AI apps (MCP)

`gist-mcp` serves your mail to AI apps over the Model Context Protocol. It
runs on your computer and reads Gist's own database, so mail goes only to the
AI app you connect. In Claude Code:

```sh
claude mcp add gist -- gist-mcp
```

In Claude Desktop, Cursor and other apps, add a local (stdio) server whose
command is `gist-mcp`. Then ask things like "What did I miss this week?",
"Archive the newsletters" or "Draft a reply to Mira saying Thursday works".

Tools: `list_accounts`, `list_conversations`, `search_mail`,
`read_conversation`; `archive`, `move_to_inbox`, `trash`, `mark_read`,
`star`, `snooze`; `draft_reply` and `draft_email`, which open in Gist's
composer for you to check and send; and `send_email`, only when you allow it.

Settings → AI apps decides what they may do: organising mail is on by
default, sending is off, and accounts can be left out. AI apps never see
Trash, sign-in codes or security messages. Changes show at once in a running
Gist, which pushes them to the server.

## Keyboard

`j`/`k` next/previous conversation · `n`/`p` next/previous message in it · `Space` gist · `r`/`a` reply/reply all · `f` forward · `v` formatted/plain · `d` AI draft ·
`c` compose · `e` archive · `h` snooze · `z` undo · `#` delete · `i` back to inbox · `s` star ·
`u` read/unread · `g` then `i/o/s/z/t/a/d` go to Inbox, Other, Starred, Snoozed, Sent, Archive, Trash ·
`/` search · `Ctrl+K` commands · `Ctrl+1…9`/`Ctrl+0` one account/all ·
`Ctrl+R` sync · `Ctrl+,` settings · `?` all shortcuts. Single-key shortcuts
are off while you type in a field or have a dialog open.

## Layout

```
core/            Rust engine (static library)
  src/engine.rs  command dispatch, sync workers, IDLE, send, AI, OAuth flow
  src/imap.rs    connect, folder discovery, UID sync, pushing queued changes
  src/parse.rs   MIME parsing: headers, text/HTML bodies, attachments
  src/render.rs  HTML sanitizer (ammonia), remote-content and tracker blocking
  src/mcp.rs     MCP server for AI apps (src/bin/gist-mcp.rs runs it on stdio)
  src/storage.rs SQLite schema, migrations, queued operations
  src/smtp.rs    message building and sending (lettre)
  src/ai.rs      provider adapters with streaming
  src/oauth.rs   PKCE loopback flow, token refresh, XOAUTH2
  src/secrets.rs Secret Service wrapper
  include/gist_core.h  C ABI: gist_core_call(method, json) + event callback
src/             Qt backend (C++) and QML UI
tests/           Qt UI tests
pkgbuild/        Arch packaging
```

Data lives in `~/.local/share/gist/gist.db`. Set `GIST_DATA_DIR` to use
another directory.

## Roadmap

- **Publish to the AUR** as `gist-mail`. `pkgbuild/PKGBUILD` and `.SRCINFO`
  are ready and build from the v0.4.0 tarball; waiting on AUR account
  registration, which is temporarily closed. Once an account with an SSH key
  exists: clone `ssh://aur@aur.archlinux.org/gist-mail.git`, copy both files
  in, commit and push. For later releases: `bin/bump-version X.Y.Z`, tag, then
  `updpkgsums` and regenerate `.SRCINFO`.
- **Test against live servers**: Gmail sign-in and sync work on a real
  account, and sending and IDLE are checked against a real server by
  `bin/test-live`. Sending through Gmail and Microsoft 365 sign-in still need
  a run on real accounts.
- **Translations**: Danish strings for the account and settings dialogs.

## License

MIT, see [LICENSE](LICENSE).
