# Moonproof — Midnight Presentation Deck

Slidev presentation introducing **Moonproof** to the Midnight Network team: goals, ecosystem gaps, native polyglot architecture, side-by-side comparison with `@midnight-ntwrk/*`, six solved engineering problems (RFCs 0007–0015), verified OwlID migration case study, and roadmap/collaboration opportunities.

## Run Locally (Interactive + Presenter Mode)

```bash
cd presentation
bun install
bun run dev
```

- Slides: `http://localhost:3030`
- Presenter mode (with speaker notes): `http://localhost:3030/presenter`
- Overview grid: `http://localhost:3030/overview`

## Build Static Site or Export PDF

```bash
bun run build    # outputs static SPA in presentation/dist/
bun run export   # exports PDF (requires playwright-chromium)
```
