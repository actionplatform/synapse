# Synapse GitHub Pages site

Landing page and documentation for Synapse. Next.js static export, Tailwind CSS 4.

The docs are the Markdown files in `../../docs`, read at build time. `../../docs/index.json` defines the sidebar groups, page order, titles and descriptions. To add a page, create the `.md` file and list it in `index.json`.

```bash
npm install
npm run dev          # http://localhost:3200
npm run lint && npm run typecheck && npm run build   # static site in out/
```

Set `NEXT_BASE_PATH` to serve under a sub-path, and `NEXT_PUBLIC_SITE_URL` to set the canonical origin used by the sitemap and robots.txt.
