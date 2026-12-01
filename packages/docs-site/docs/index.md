---
pageType: custom
title: Moonproof — Native Midnight Developer Framework
description: Single-binary Rust developer framework, simulator, privacy auditor, 5D circuit/DUST profiler, package manager, LSP, MCP server, and 9-language SDK for Midnight.
---

<div class="mp-landing">
<section class="mp-hero-wrap">
<div class="mp-container">
<div class="mp-hero-grid">
<div class="mp-hero-left">
<div class="mp-eyebrow"><span class="mp-eyebrow-dot"></span>MIDNIGHT DEVELOPER FRAMEWORK · SINGLE BINARY</div>
<h1 class="mp-hero-title">Build, audit &amp; deploy Midnight contracts at <span class="mp-gradient">native speed</span></h1>
<p class="mp-hero-lead">One Rust toolchain for the entire Compact lifecycle: millisecond in-process simulation, deep IR coverage, static &amp; dynamic privacy auditing, 5D circuit/DUST profiling, Node-free packages, native MCP for AI coding agents, and typed SDKs for 9 languages.</p>
<div class="mp-cta-row">
<a href="./getting-started/quickstart" class="mp-btn mp-btn--primary">60-Second Quickstart →</a>
<a href="./getting-started/installation" class="mp-btn mp-btn--outline">Install Guide</a>
<a href="./reference/cli" class="mp-btn mp-btn--ghost">CLI Reference</a>
</div>
</div>
<div class="mp-hero-right">
<div class="mp-terminal">
<div class="mp-terminal__bar">
<span class="mp-dot mp-dot--r"></span>
<span class="mp-dot mp-dot--y"></span>
<span class="mp-dot mp-dot--g"></span>
<span class="mp-terminal__title">moonproof — simulator, privacy audit &amp; profiler</span>
</div>
<div class="mp-terminal__body">
<div class="mp-t-line"><span class="mp-t-teal">$</span> <span class="mp-t-bold">moonproof test --coverage --privacy-audit=fail</span></div>
<div class="mp-t-line"><span class="mp-t-green">✓</span> <span class="mp-t-bold">vault</span> <span class="mp-t-dim">6 passed · 0 failed · 42ms (in-process)</span></div>
<div class="mp-t-line"><span class="mp-t-indigo">▸ Coverage</span>  circuits <span class="mp-t-green">100%</span> (4/4) · branches <span class="mp-t-green">100%</span> (8/8)</div>
<div class="mp-t-line"><span class="mp-t-indigo">▸ Privacy</span>   <span class="mp-t-green">PASS</span> · 0 leaks across 18 transcripts</div>
<div class="mp-t-gap"></div>
<div class="mp-t-line"><span class="mp-t-teal">$</span> <span class="mp-t-bold">moonproof audit --fail-on medium</span></div>
<div class="mp-t-line"><span class="mp-t-green">✓</span> <span class="mp-t-bold">MP001–MP005</span> <span class="mp-t-dim">static IR taint clean (0 findings)</span></div>
<div class="mp-t-gap"></div>
<div class="mp-t-line"><span class="mp-t-teal">$</span> <span class="mp-t-bold">moonproof profile --check</span></div>
<div class="mp-t-line"><span class="mp-t-cyan">Contract</span>    <span class="mp-t-bold">vault</span> <span class="mp-t-dim">(ledger9 · initial-parameters)</span></div>
<div class="mp-t-line">  deposit   k=<span class="mp-t-bold">13</span>  rows=5,812 / 8,192   <span class="mp-t-green">71% ok</span></div>
<div class="mp-t-line">  withdraw  k=<span class="mp-t-bold">14</span>  rows=14,190 / 16,384 <span class="mp-t-amber">87% k-cliff</span></div>
<div class="mp-t-line"><span class="mp-t-green">✓</span> Matches <span class="mp-t-dim">.moonproof-profile</span> · passes=1 · DUST ok</div>
</div>
</div>
</div>
</div>
<div class="mp-install-strip">
<div class="mp-install-row">
<span class="mp-install-os">macOS / Linux</span>
<span class="mp-install-prompt">$</span>
<code class="mp-install-cmd">curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh</code>
</div>
<div class="mp-install-alts">Also available for <a href="./getting-started/installation#option-2-windows-powershell">Windows PowerShell</a> · <a href="./getting-started/installation#option-3-homebrew-macos--linux">Homebrew</a> · <a href="./getting-started/installation#standalone-proof-server-docker--ghcr">Docker GHCR</a> · <a href="./getting-started/installation#option-4-build-from-source-rust">Cargo</a></div>
</div>
</div>
</section>
<section class="mp-section mp-section--compact">
<div class="mp-container">
<div class="mp-stats-bar">
<div class="mp-stat-item">
<div class="mp-stat-num">32</div>
<div class="mp-stat-label">CLI commands, one binary</div>
</div>
<div class="mp-stat-item">
<div class="mp-stat-num">9</div>
<div class="mp-stat-label">Typed SDK languages</div>
</div>
<div class="mp-stat-item">
<div class="mp-stat-num">0</div>
<div class="mp-stat-label">Docker needed for tests</div>
</div>
<div class="mp-stat-item">
<div class="mp-stat-num">&lt;800 KB</div>
<div class="mp-stat-label">Gzipped WASM runtime</div>
</div>
<div class="mp-stat-item">
<div class="mp-stat-num">100%</div>
<div class="mp-stat-label">Agentic benchmark pass</div>
</div>
</div>
</div>
</section>
<section class="mp-section">
<div class="mp-container">
<div class="mp-section-head">
<span class="mp-section-kicker">CAPABILITIES</span>
<h2 class="mp-section-title">Everything you need to ship Compact contracts</h2>
<p class="mp-section-sub">Replace fragile scripts, Docker-heavy unit tests, and manual privacy reviews with one fast, schema-validated toolchain.</p>
</div>
<div class="mp-bento-featured">
<a href="./guides/testing-and-coverage" class="mp-card mp-card--featured">
<span class="mp-card__badge">SIMULATOR · COVERAGE · TRACES</span>
<div class="mp-card__title">Zero-Docker Simulator &amp; Deep IR Coverage</div>
<div class="mp-card__desc">Execute compiled Compact IR in milliseconds with snapshots, multi-account impersonation, <code>-vvv</code> execution traces, and per-branch / per-assert pass-and-revert coverage exported to JSON and LCOV.</div>
<span class="mp-card__link">Explore testing &amp; coverage →</span>
</a>
<a href="./guides/privacy-auditing" class="mp-card mp-card--featured">
<span class="mp-card__badge">MP001 – MP005 · SARIF 2.1.0</span>
<div class="mp-card__title">Static &amp; Dynamic Privacy Auditing</div>
<div class="mp-card__desc">Catch witness disclosures, derived leaks, implicit control-flow leaks, weak commitment salts, and unconstrained witnesses before deployment — statically via IR taint analysis and dynamically during simulation.</div>
<span class="mp-card__link">Read the privacy rules →</span>
</a>
</div>
<div class="mp-bento-grid">
<a href="./guides/profiling" class="mp-card">
<span class="mp-card__badge">ZKIR · 5D BUDGET · DUST</span>
<div class="mp-card__title">Circuit &amp; Block-Budget Profiler</div>
<div class="mp-card__desc">Measure exact Halo2 <code>k</code>/rows, 85% <code>k</code>-cliff warnings, 5D block-budget bottlenecks, DUST fees, and CI <code>.moonproof-profile</code> regression gates.</div>
</a>
<a href="./guides/package-manager" class="mp-card">
<span class="mp-card__badge">ZERO NODE_MODULES</span>
<div class="mp-card__title">Node-Free Package Manager</div>
<div class="mp-card__desc">Pin OpenZeppelin or internal Compact libraries from Git, paths, or npm tarballs with SHA-256 <code>moonproof.lock</code> and automatic <code>COMPACT_PATH</code> wiring.</div>
</a>
<a href="./guides/deployment-and-contracts" class="mp-card">
<span class="mp-card__badge">SANS-I/O · RESUMABLE</span>
<div class="mp-card__title">DAG &amp; Incremental Deployer</div>
<div class="mp-card__desc">Deploy contract graphs with <code>@contract:&lt;name&gt;</code> sentinels, automatic multi-tx splitting for large verifier keys, crash-safe journals, and on-chain verification.</div>
</a>
<a href="./sdks/overview" class="mp-card">
<span class="mp-card__badge">NAPI · WASM · UNIFFI</span>
<div class="mp-card__title">9-Language SDKs &amp; Local Prover</div>
<div class="mp-card__desc">Typed contract handles for Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and Dart — backed by native proving, browser WASM, and an HTTP proof server.</div>
</a>
<a href="./guides/editor-and-lsp" class="mp-card">
<span class="mp-card__badge">LSP · VS CODE · ZED</span>
<div class="mp-card__title">Compiler-Backed LSP &amp; Extensions</div>
<div class="mp-card__desc">Live <code>compactc</code> diagnostics, inline <code>MP001</code>–<code>MP005</code> warnings, circuit <code>k</code>/rows CodeLens, go-to-definition, <code>moonproof fmt</code>, and VS Code &amp; Zed extensions.</div>
</a>
<a href="./reference/ai-agents" class="mp-card">
<span class="mp-card__badge">MCP · SKILLS · JSON</span>
<div class="mp-card__title">Native MCP Server &amp; Agent Skills</div>
<div class="mp-card__desc">Zero-Node <code>moonproof mcp</code> server (6 atomic tools), <code>moonproof agent init</code> Compact skills, strict <code>--json</code> stdout everywhere, and <code>/llms.txt</code> docs.</div>
</a>
</div>
</div>
</section>
<section class="mp-section">
<div class="mp-container">
<div class="mp-agent-panel">
<div class="mp-agent-left">
<span class="mp-section-kicker">AGENT-NATIVE TOOLING</span>
<h2 class="mp-section-title">Built from day one for AI coding agents</h2>
<p class="mp-section-sub">Give Claude Code, Cursor, Codex, Zed, and Antigravity deterministic compiler, simulator, privacy, and circuit-budget feedback — without fragile shell wrappers.</p>
<div class="mp-agent-list">
<div class="mp-agent-item">
<span class="mp-agent-tag">MCP</span>
<div><strong><code>moonproof mcp</code></strong> — Native stdio JSON-RPC server with 6 atomic tools (<code>compact_check</code>, <code>compact_test</code>, <code>compact_inspect</code>, <code>compact_profile</code>, <code>compact_docs</code>, <code>compact_fmt_fixup</code>).</div>
</div>
<div class="mp-agent-item">
<span class="mp-agent-tag">SKILLS</span>
<div><strong><code>moonproof agent init</code></strong> — Scaffolds <code>AGENTS.md</code>, <code>.mcp.json</code>, and Compact Agent Skills (plus optional <code>CLAUDE.md</code> and Cursor rules).</div>
</div>
<div class="mp-agent-item">
<span class="mp-agent-tag">JSON</span>
<div><strong>Strict <code>--json</code> &amp; <code>/llms.txt</code></strong> — Every command emits clean structured JSON on stdout (logs on stderr), paired with machine-readable <code>llms-full.txt</code> docs.</div>
</div>
</div>
<div class="mp-cta-row mp-cta-row--tight mp-agent-actions">
<a href="./reference/ai-agents" class="mp-btn mp-btn--outline">AI Agents &amp; MCP Guide →</a>
<a href="https://github.com/salamaashoush/moonproof/tree/main/evals" target="_blank" rel="noopener noreferrer" class="mp-btn mp-btn--ghost">Benchmark Suite on GitHub ↗</a>
</div>
</div>
<div class="mp-agent-right">
<div class="mp-bench-card">
<div class="mp-bench-head">
<span class="mp-bench-kicker">9-TASK COMPACT BENCHMARK</span>
<span class="mp-bench-pill">Baseline vs MCP + Skills</span>
</div>
<div class="mp-bench-metric">
<div class="mp-bench-row">
<span class="mp-bench-label">First-shot pass (<code>secure_pass@1</code>)</span>
<span class="mp-bench-delta"><span class="mp-bench-old">55.6%</span> → <span class="mp-bench-new">100.0%</span></span>
</div>
<div class="mp-bench-bars">
<div class="mp-bar-track"><div class="mp-bar-fill mp-bar-fill--base" style="width: 55.6%"></div></div>
<div class="mp-bar-track"><div class="mp-bar-fill mp-bar-fill--full" style="width: 100%"></div></div>
</div>
</div>
<div class="mp-bench-metric">
<div class="mp-bench-row">
<span class="mp-bench-label">Privacy pass (<code>MP001</code>–<code>MP005</code>)</span>
<span class="mp-bench-delta"><span class="mp-bench-old">66.7%</span> → <span class="mp-bench-new">100.0%</span></span>
</div>
<div class="mp-bench-bars">
<div class="mp-bar-track"><div class="mp-bar-fill mp-bar-fill--base" style="width: 66.7%"></div></div>
<div class="mp-bar-track"><div class="mp-bar-fill mp-bar-fill--full" style="width: 100%"></div></div>
</div>
</div>
<div class="mp-bench-stats">
<div class="mp-bench-mini">
<div class="mp-bench-mini-val">-43%</div>
<div class="mp-bench-mini-label">Median time (301.9s → 173.0s)</div>
</div>
<div class="mp-bench-mini">
<div class="mp-bench-mini-val">-33%</div>
<div class="mp-bench-mini-label">Median turns (15 → 10)</div>
</div>
</div>
<div class="mp-bench-foot">Graded on compilation, simulator behavior, privacy rules, and circuit budgets. <a href="https://github.com/salamaashoush/moonproof/tree/main/evals" target="_blank" rel="noopener noreferrer">View <code>evals/</code> on GitHub →</a></div>
</div>
</div>
</div>
</div>
</section>
<section class="mp-section">
<div class="mp-container">
<div class="mp-sdk-banner">
<div class="mp-sdk-banner__head">
<span class="mp-section-kicker">POLYGLOT RUNTIME</span>
<h2 class="mp-section-title">One CLI, one Rust engine, every host language</h2>
<p class="mp-section-sub">Write your Compact contracts once and generate idiomatic, type-safe bindings for backend services, dApps, mobile wallets, and browsers.</p>
</div>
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
</div>
</div>
</section>
<section class="mp-section">
<div class="mp-container">
<div class="mp-section-head">
<span class="mp-section-kicker">DAILY WORKFLOW</span>
<h2 class="mp-section-title">From empty directory to verified deployment</h2>
</div>
<div class="mp-workflow-list">
<div class="mp-workflow-row">
<span class="mp-workflow-step">01 · Scaffold</span>
<code class="mp-workflow-cmd">moonproof init my-app --language rust</code>
<span class="mp-workflow-desc">Creates <code>moonproof.toml</code>, starter Compact contract, native tests, and <code>AGENTS.md</code>.</span>
</div>
<div class="mp-workflow-row">
<span class="mp-workflow-step">02 · Packages</span>
<code class="mp-workflow-cmd">moonproof pkg install --locked</code>
<span class="mp-workflow-desc">Materializes pinned Compact libraries into <code>.moonproof/deps/</code> with SHA-256 verification.</span>
</div>
<div class="mp-workflow-row">
<span class="mp-workflow-step">03 · Build</span>
<code class="mp-workflow-cmd">moonproof build</code>
<span class="mp-workflow-desc">Compiles contracts via pinned <code>compactc</code>, runs multi-target codegen, and builds host code.</span>
</div>
<div class="mp-workflow-row">
<span class="mp-workflow-step">04 · Test &amp; Audit</span>
<code class="mp-workflow-cmd">moonproof test --coverage --privacy-audit=fail</code>
<span class="mp-workflow-desc">Executes tests in milliseconds on the in-process simulator with IR coverage and leak detection.</span>
</div>
<div class="mp-workflow-row">
<span class="mp-workflow-step">05 · CI Gate</span>
<code class="mp-workflow-cmd">moonproof check --json</code>
<span class="mp-workflow-desc">Validates manifest schema, contract DAG, and static IR privacy rules (<code>MP001</code>–<code>MP005</code>).</span>
</div>
<div class="mp-workflow-row">
<span class="mp-workflow-step">06 · Profile</span>
<code class="mp-workflow-cmd">moonproof profile --check</code>
<span class="mp-workflow-desc">Verifies Halo2 <code>k</code>/rows, 5D block budgets, DUST fees, and guards against cost regressions.</span>
</div>
<div class="mp-workflow-row">
<span class="mp-workflow-step">07 · Deploy</span>
<code class="mp-workflow-cmd">moonproof deploy --network preprod</code>
<span class="mp-workflow-desc">Executes the dependency DAG with crash-safe resume journaling and incremental VK passes.</span>
</div>
</div>
</div>
</section>
<section class="mp-section mp-section--bottom">
<div class="mp-container">
<div class="mp-bottom-cta">
<div>
<h2 class="mp-bottom-cta__title">Ready to build on Midnight?</h2>
<p class="mp-bottom-cta__sub">Install the single binary and run your first audited contract test in under 60 seconds.</p>
</div>
<div class="mp-cta-row mp-cta-row--tight">
<a href="./getting-started/quickstart" class="mp-btn mp-btn--primary">Start Quickstart →</a>
<a href="./getting-started/overview" class="mp-btn mp-btn--outline">Read Overview</a>
<a href="./reference/architecture" class="mp-btn mp-btn--outline">Architecture</a>
</div>
</div>
</div>
</section>
</div>
