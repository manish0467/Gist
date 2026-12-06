# Gist website

Static site served by Cloudflare Workers (static assets, no Worker code).

```
site/
  wrangler.jsonc     Worker name (gist-mail) and the assets folder
  public/            everything that is served
    index.html  styles.css  main.js  404.html  _headers
    icon.svg  og.png  fonts/  shots/
    og-src.html      source of og.png (1200x630)
```

## Preview

```sh
cd site/public && python3 -m http.server 8765   # http://127.0.0.1:8765
```

## Deploy

By hand, from `site/`:

```sh
npx wrangler login     # once
npx wrangler deploy    # -> https://gist-mail.<your-subdomain>.workers.dev
```

Automatically: `.github/workflows/site.yml` deploys on every push to `main`
that touches `site/`. Add two repository secrets first:
`CLOUDFLARE_API_TOKEN` (a token with "Workers Scripts: Edit") and
`CLOUDFLARE_ACCOUNT_ID`.

If the site moves to another address, update the absolute `og:image` URL in
`public/index.html`.

## Screenshots and preview image

`shots/*.webp` come from the app itself, rendered offscreen at 2x with
fictional mail. `og.png` is `og-src.html` captured at 1200x630:

```sh
chromium --headless=new --hide-scrollbars --window-size=1200,630 \
  --screenshot=public/og.png http://127.0.0.1:8765/og-src.html
```

Fonts: Bricolage Grotesque and JetBrains Mono, both SIL Open Font License.
