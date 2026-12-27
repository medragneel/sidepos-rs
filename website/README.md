# sidePos marketing website

A lightweight, responsive French-first landing page for sidePos, with Algerian-market messaging and a minimal Oat-inspired visual direction.

## Preview locally

Open `index.html` in a browser, or serve the `website` directory with any static file server:

```bash
cd website
python3 -m http.server 8000
```

Then visit http://localhost:8000.

## Deploy

This is a static site. Publish the `website/` directory with GitHub Pages, Cloudflare Pages, Netlify, or any static hosting provider. No build step or backend is required.

## Notes

- French is the default language; Algerian Arabic copy is included as a local-market touchpoint.
- All product and download links point to the sidePos GitHub repository and releases page.
- The dashboard shown in the hero is an illustrative mockup, not a live capture of the application.
- Performance language describes the project's Rust + local SQLite + offline-first architecture; no benchmark numbers are claimed.
