# Gist

A lightweight, keyboard-first, native email client for Arch Linux and Omarchy.
Rust handles mail (IMAP, SMTP, SQLite, AI calls) and Qt 6 / QML handles the
Wayland UI. Mail is cached locally, so reading and searching work offline;
changes you make offline are queued and pushed on the next sync.

## Features

- Unified Inbox, Starred, Sent, Archive and Trash across accounts. Folders are
  matched to the server's own (Gmail `[Gmail]/All Mail`, Outlook "Deleted
  Items", and so on).
- Real-time new mail over IMAP IDLE, with polling fallback for servers
  without IDLE.
- Read, star, archive and delete sync back to the server. Deleting from Trash
  removes the message permanently.
- Compose, reply and reply-all over SMTP, with proper `In-Reply-To` /
  `References` headers. Sent mail is saved to the server's Sent folder.
- HTML mail rendered natively (no browser engine). Everything passes an
  allowlist sanitizer: no scripts, style sheets, forms or event handlers.
  Inline (`cid:`) images show; remote images (usually tracking pixels) are
  blocked until you load them once or trust the sender. `v` switches to the
  plain-text version.
- Attachments: open with the default app or save anywhere. Attach files from a
  picker or by drag and drop; forward a message with its attachments.
  `mailto:` links open the composer.
- AI ("get the gist"): bullet summaries, reply drafts in three tones, and
  questions about the open email. Works with Ollama locally or with Anthropic
  Claude, OpenAI (or any OpenAI-compatible server) and Google Gemini.
  Responses stream in as they are generated.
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

## Keyboard

`j`/`k` move · `Space` gist · `r`/`a` reply/reply all · `f` forward · `v` formatted/plain · `d` AI draft ·
`c` compose · `e` archive · `#` delete · `i` back to inbox · `s` star ·
`u` read/unread · `g` then `i/s/t/a/d` go to folder · `/` search ·
`Ctrl+R` sync · `Ctrl+,` settings · `?` all shortcuts. Single-key shortcuts
are off while you type in a field or have a dialog open.

## Layout

```
core/            Rust engine (static library)
  src/engine.rs  command dispatch, sync workers, IDLE, send, AI, OAuth flow
  src/imap.rs    connect, folder discovery, UID sync, pushing queued changes
  src/parse.rs   MIME parsing: headers, text/HTML bodies, attachments
  src/render.rs  HTML sanitizer (ammonia), remote-content blocking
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
  are ready and build from the v0.3.0 tarball; waiting on AUR account
  registration, which is temporarily closed. Once an account with an SSH key
  exists: clone `ssh://aur@aur.archlinux.org/gist-mail.git`, copy both files
  in, commit and push. For later releases: `bin/bump-version X.Y.Z`, tag, then
  `updpkgsums` and regenerate `.SRCINFO`.
- **Test against live servers**: Gmail sign-in and sync work on a real
  account. IDLE, SMTP sending and Microsoft 365 sign-in are covered by unit
  tests only so far.
- **Remote images**: confirm the rich text view loads them once allowed;
  if not, download them in the background like inline images.
- **Conversations**: group the message list into threads.
- **Translations**: Danish strings for the account and settings dialogs.
- **`mailto:` handler**: register Gist as the system mail app.

## License

MIT, see [LICENSE](LICENSE).
