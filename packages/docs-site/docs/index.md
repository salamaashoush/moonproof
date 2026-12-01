---
pageType: doc
sidebar: false
---

<div class="mp-hero">
  <div class="mp-eyebrow">MIDNIGHT DEVELOPER FRAMEWORK · SINGLE BINARY · DUAL-LICENSED MIT / APACHE-2.0</div>
  <h1 class="mp-h1">Build, audit &amp; deploy Midnight contracts at <span class="mp-gradient">native speed</span></h1>
  <p class="mp-hero-sub">
    Moonproof is a high-performance Rust toolchain for the Midnight blockchain: millisecond in-process simulation, deep IR coverage, static &amp; dynamic privacy auditing, 5D circuit/DUST profiling, a Node-free Compact package manager, incremental deployment, and typed SDKs for 9 languages.
  </p>
  <div class="mp-cta-row">
    <a href="./getting-started/quickstart" class="mp-btn mp-btn--primary">60-Second Quickstart →</a>
    <a href="./getting-started/installation" class="mp-btn mp-btn--outline">Install Guide</a>
    <a href="./reference/cli" class="mp-btn mp-btn--outline">CLI Reference</a>
    <a href="./guides/configuration" class="mp-btn mp-btn--outline">moonproof.toml</a>
  </div>
  <div class="mp-install-box">
    <div class="mp-install-bar">
      <span class="mp-install-os">macOS / Linux</span>
      <span class="mp-install-prompt">$</span>
      <span>curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh</span>
    </div>
    <div class="mp-install-bar">
      <span class="mp-install-os">Windows</span>
      <span class="mp-install-prompt">&gt;</span>
      <span>irm https://github.com/salamaashoush/moonproof/releases/latest/download/install.ps1 | iex</span>
    </div>
  </div>
</div>

<div class="mp-stats">
  <div class="mp-stat">
    <div class="mp-stat__num">32</div>
    <div class="mp-stat__label">CLI commands in one binary</div>
  </div>
  <div class="mp-stat">
    <div class="mp-stat__num">9</div>
    <div class="mp-stat__label">Typed SDK target languages</div>
  </div>
  <div class="mp-stat">
    <div class="mp-stat__num">0</div>
    <div class="mp-stat__label">Docker containers needed for unit tests</div>
  </div>
  <div class="mp-stat">
    <div class="mp-stat__num">&lt;800 KB</div>
    <div class="mp-stat__label">Gzipped browser WASM runtime</div>
  </div>
  <div class="mp-stat">
    <div class="mp-stat__num">100%</div>
    <div class="mp-stat__label">9-task agentic Compact eval pass rate</div>
  </div>
</div>

<div class="mp-terminal">
  <div class="mp-terminal__bar">
    <span class="mp-dot mp-dot--r"></span>
    <span class="mp-dot mp-dot--y"></span>
    <span class="mp-dot mp-dot--g"></span>
    <span class="mp-terminal__title">moonproof — zero-Docker simulator, privacy audit &amp; profiler</span>
  </div>
  <pre class="mp-terminal__body"><span class="mp-t-teal">$</span> <span class="mp-t-bold">moonproof test --coverage --privacy-audit=fail</span>
<span class="mp-t-green">✓</span> <span class="mp-t-bold">vault</span>  <span class="mp-t-dim">6 passed · 0 failed · 42ms (in-process simulator)</span>
<span class="mp-t-indigo">▸ Coverage</span>   circuits <span class="mp-t-green">100%</span> (4/4) · branches <span class="mp-t-green">100%</span> (8/8) · asserts <span class="mp-t-green">100%</span> (pass+revert)
<span class="mp-t-indigo">▸ Privacy</span>    <span class="mp-t-green">PASS</span> · 0 witness leaks across 18 dynamic transcripts (MP001–MP005 clean)

<span class="mp-t-teal">$</span> <span class="mp-t-bold">moonproof profile --check</span>
<span class="mp-t-cyan">Contract</span>     <span class="mp-t-bold">vault</span>  <span class="mp-t-dim">(ledger9 · initial-parameters)</span>
  deposit     k=<span class="mp-t-bold">13</span>  rows=5,812 / 8,192  <span class="mp-t-green">(71% headroom)</span>   bottleneck=compute
  withdraw    k=<span class="mp-t-bold">14</span>  rows=14,190 / 16,384 <span class="mp-t-amber">(87% k-cliff!)</span>   bottleneck=compute
<span class="mp-t-green">✓</span> Baseline matches <span class="mp-t-dim">.moonproof-profile</span> · deploy passes=1 · est. DUST verified</pre>
</div>

## Everything you need to ship Compact contracts

<div class="mp-cards">
  <a href="./guides/testing-and-coverage" class="mp-card">
    <span class="mp-card__badge">SIMULATOR · COVERAGE</span>
    <div class="mp-card__title">Zero-Docker Simulator &amp; Deep IR Coverage</div>
    <div class="mp-card__desc">Execute Compact IR in milliseconds with snapshots, multi-account impersonation, <code>-vvv</code> execution traces, and per-branch / per-assert pass-and-revert coverage exported to JSON and LCOV.</div>
  </a>
  <a href="./guides/privacy-auditing" class="mp-card">
    <span class="mp-card__badge">MP001 – MP005 · SARIF</span>
    <div class="mp-card__title">Static &amp; Dynamic Privacy Auditing</div>
    <div class="mp-card__desc">Catch witness disclosures, derived leaks, implicit control-flow leaks, weak commitment randomness, and unconstrained witnesses before deployment — statically via IR taint analysis and dynamically during tests.</div>
  </a>
  <a href="./guides/profiling" class="mp-card">
    <span class="mp-card__badge">ZKIR · 5D BUDGET · DUST</span>
    <div class="mp-card__title">Circuit Cost &amp; Block-Budget Profiler</div>
    <div class="mp-card__desc">Measure exact Halo2 <code>k</code>/rows, 85% <code>k</code>-cliff warnings, 5D block-budget bottlenecks, DUST deploy fees, and automatic incremental pass splits with <code>.moonproof-profile</code> CI regression checks.</div>
  </a>
  <a href="./guides/package-manager" class="mp-card">
    <span class="mp-card__badge">ZERO NODE_MODULES</span>
    <div class="mp-card__title">Node-Free Compact Package Manager</div>
    <div class="mp-card__desc">Pin OpenZeppelin or internal Compact libraries from Git, local paths, or npm tarballs in <code>moonproof.toml</code> with SHA-256 <code>moonproof.lock</code> verification and automatic <code>COMPACT_PATH</code> wiring.</div>
  </a>
  <a href="./guides/deployment-and-contracts" class="mp-card">
    <span class="mp-card__badge">SANS-I/O · RESUMABLE</span>
    <div class="mp-card__title">DAG &amp; Incremental Deployment Engine</div>
    <div class="mp-card__desc">Deploy multi-contract dependency graphs with <code>@contract:&lt;name&gt;</code> sentinels, automatic multi-tx splitting for oversized verifier keys, atomic crash-safe journaling, and on-chain VK verification.</div>
  </a>
  <a href="./sdks/overview" class="mp-card">
    <span class="mp-card__badge">NAPI · WASM · UNIFFI</span>
    <div class="mp-card__title">9-Language Bindings &amp; Local Prover</div>
    <div class="mp-card__desc">Generate strongly typed contract handles for Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and Dart — backed by native proving, browser WASM (&lt;800 KB gzip), and an HTTP proof server.</div>
  </a>
  <a href="./guides/editor-and-lsp" class="mp-card">
    <span class="mp-card__badge">LSP · VS CODE · ZED</span>
    <div class="mp-card__title">Compiler-Backed LSP, Formatter &amp; Extensions</div>
    <div class="mp-card__desc">Real-time <code>compactc</code> diagnostics, inline <code>MP001</code>–<code>MP005</code> privacy warnings, circuit <code>k</code>/rows CodeLens, cross-file go-to-definition, <code>moonproof fmt</code>/<code>fixup</code>, and native VS Code &amp; Zed extensions.</div>
  </a>
  <a href="./reference/ai-agents" class="mp-card">
    <span class="mp-card__badge">MCP · SKILLS · EVALS</span>
    <div class="mp-card__title">Native MCP Server &amp; Agentic Workflows</div>
    <div class="mp-card__desc">Zero-Node <code>moonproof mcp</code> server (6 atomic tools), <code>moonproof agent init</code> progressive-disclosure Compact skills, deterministic error remediation, and verified 100% pass rates on 9-task LLM evals.</div>
  </a>
</div>

## One CLI across every language

<div class="mp-lang-strip">
  <a href="./sdks/rust" class="mp-lang-pill">Rust</a>
  <a href="./sdks/typescript" class="mp-lang-pill">TypeScript / Bun / Node</a>
  <a href="./sdks/typescript#browser-wasm" class="mp-lang-pill">Browser WASM</a>
  <a href="./sdks/ffi-languages#python" class="mp-lang-pill">Python</a>
  <a href="./sdks/ffi-languages#go" class="mp-lang-pill">Go</a>
  <a href="./sdks/ffi-languages#kotlin" class="mp-lang-pill">Kotlin / JVM</a>
  <a href="./sdks/ffi-languages#swift" class="mp-lang-pill">Swift</a>
  <a href="./sdks/ffi-languages#c" class="mp-lang-pill">C# / .NET</a>
  <a href="./sdks/ffi-languages#ruby" class="mp-lang-pill">Ruby</a>
  <a href="./sdks/overview#supported-targets" class="mp-lang-pill">Dart / Flutter</a>
</div>

## Daily workflow at a glance

| Step | Command | What it does |
| --- | --- | --- |
| Scaffold | `moonproof init my-app --language rust` | Creates a project with `moonproof.toml`, contracts, tests, `README.md`, and `AGENTS.md`. |
| Dependencies | `moonproof pkg install --locked` | Materializes pinned Compact libraries into `.moonproof/deps/` and verifies SHA-256 hashes. |
| Build | `moonproof build` | Compiles `.compact` circuits via pinned `compactc`, runs multi-target codegen, and builds host code. |
| Test & Audit | `moonproof test --coverage --privacy-audit=fail` | Runs native tests against the in-process simulator with deep IR coverage and leak detection. |
| CI Gate | `moonproof check --json` | Validates `moonproof.toml`, contract dependency DAG, and static IR privacy rules in one command. |
| Profile | `moonproof profile --check` | Computes exact `k`/rows, 5D block budget, DUST fees, and guards against cost regressions. |
| Deploy | `moonproof deploy --network preprod` | Executes the DAG plan with atomic resume journaling and incremental VK passes. |

Next steps: [Overview](/getting-started/overview) · [Installation](/getting-started/installation) · [60-Second Quickstart](/getting-started/quickstart) · [Editor & LSP](/guides/editor-and-lsp) · [AI Agents, MCP & Evals](/reference/ai-agents)
