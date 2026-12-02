---
theme: default
title: Moonproof — Native-First Polyglot Stack for Midnight
info: |
  ## Moonproof
  The Native-First, Polyglot Toolchain & ZK Proving Stack for Midnight.
class: text-center
highlighter: shiki
drawings:
  persist: false
transition: slide-left
colorSchema: dark
fonts:
  sans: Inter
  mono: JetBrains Mono
aspectRatio: 16/9
canvasWidth: 980
---

<div class="mp-hero pt-4">

<div class="lunar-orb"></div>

# Moonproof

<div class="text-2xl mt-4 font-light text-slate-200">
The <span class="accent">Native-First, Polyglot</span> Toolchain &amp; ZK Stack for <span class="accent-indigo">Midnight</span>
</div>

<div class="flex justify-center gap-3 mt-9">
  <span class="chip chip-indigo">Pure Rust Core</span>
  <span class="chip chip-teal">9 Languages + WASM</span>
  <span class="chip">Ledger 9 &amp; Compact 0.36</span>
  <span class="chip chip-amber">Proven on OwlID</span>
</div>

</div>

<!--
Welcome everyone. Today I'm presenting Moonproof — a native-first, polyglot developer toolchain, SDK, and proving stack built directly over Midnight's Rust ledger crates.
-->

---
layout: default
---

# Why Now: Four Bottlenecks Limiting Midnight Adoption

<div class="subtitle">Midnight's ledger is Rust — yet every team today is funneled through JavaScript &amp; Docker</div>

<div class="grid grid-cols-2 gap-4 mt-5">

<div class="card t-rose">
  <div class="card-h h-rose">1. The Node.js Sidecar Tax</div>
  <div class="body">Rust, Go, JVM, Python &amp; .NET backends must run a separate Node.js HTTP sidecar just to talk to Midnight.</div>
</div>

<div class="card t-amber">
  <div class="card-h h-amber">2. No Native Mobile / Desktop Proving</div>
  <div class="body">iOS, Android &amp; desktop wallets have no native SDK or local Halo2 prover — forcing browser extensions or remote servers.</div>
</div>

<div class="card t-violet">
  <div class="card-h h-violet">3. Slow, Fragmented Dev Loop</div>
  <div class="body">Heavy Docker stacks, hardcoded 6s Aura block slots, Node-locked contract deps, and no compiler-backed LSP.</div>
</div>

<div class="card t-cyan">
  <div class="card-h h-cyan">4. Silent ZK &amp; Ledger Failure Modes</div>
  <div class="body">Hidden Halo2 <code>2^k</code> cliffs, 5D block-weight deploy rejections, and accidental witness leaks surface only late.</div>
</div>

</div>

<!--
None of these are flaws in Midnight's protocol — they are gaps in the developer and runtime layer above midnight-ledger and compactc. Every enterprise backend and mobile team hits these four walls on day one.
-->

---
layout: default
---

# The Goal: Unlock Midnight Everywhere

<div class="subtitle">Expose Midnight's Rust core natively — multiplying ecosystem reach with zero protocol fragmentation</div>

<div class="grid grid-cols-4 gap-4 mt-7">
  <div class="kpi">
    <div class="kpi-val indigo">35</div>
    <div class="kpi-label">Rust Crates</div>
    <div class="kpi-sub"><code>unsafe_code = forbid</code></div>
  </div>
  <div class="kpi">
    <div class="kpi-val">9</div>
    <div class="kpi-label">Languages</div>
    <div class="kpi-sub">1 typed codegen core</div>
  </div>
  <div class="kpi">
    <div class="kpi-val amber">532 KB</div>
    <div class="kpi-label">Browser WASM</div>
    <div class="kpi-sub">-84% wire size (gzip)</div>
  </div>
  <div class="kpi">
    <div class="kpi-val">100%</div>
    <div class="kpi-label">Protocol Match</div>
    <div class="kpi-sub">3-way verified vs upstream</div>
  </div>
</div>

<div class="callout mt-8">
  <strong>Core thesis:</strong> Not a fork — an ecosystem multiplier. One verified Rust core powers <strong>native backends</strong>, <strong>mobile proving wallets</strong>, <strong>Foundry-grade CI tooling</strong>, and <strong>1-line drop-in JS acceleration</strong>.
</div>

<!--
By building directly on crates.io midnight-ledger crates with strict architectural boundaries, Moonproof writes every proving, wallet, indexer, and contract algorithm once — and ships it natively to 9 languages, mobile, desktop, CLI, and browsers.
-->

---
layout: default
---

# Architecture: One Core, Every Platform

<div class="arch-layer mt-3">
  <div class="arch-label h-teal"><span>Product Surfaces</span><span>9 Languages · IDE · Web · Mobile · CLI</span></div>
  <div class="grid grid-cols-6 gap-2">
    <div class="arch-node t-cyan"><div class="arch-node-title">CLI &amp; LSP</div><div class="arch-node-sub">28+ verbs · fmt · fixup · lsp</div></div>
    <div class="arch-node t-indigo"><div class="arch-node-title">Zero-Docker Devnet</div><div class="arch-node-sub">Native node + SQLite indexer</div></div>
    <div class="arch-node t-teal"><div class="arch-node-title">Playground</div><div class="arch-node-sub">532 KB WASM + tree-sitter</div></div>
    <div class="arch-node t-amber"><div class="arch-node-title">JS / TS SDK</div><div class="arch-node-sub">@moonproof/* (NAPI + WASM)</div></div>
    <div class="arch-node t-emerald"><div class="arch-node-title">Flutter Wallet</div><div class="arch-node-sub">iOS/Android/Desktop + Prover</div></div>
    <div class="arch-node t-violet"><div class="arch-node-title">Polyglot SDKs</div><div class="arch-node-sub">Rust · Swift · Kt · Py · Go · C# · Rb</div></div>
  </div>
</div>

<div class="arch-arrow">▼</div>

<div class="arch-layer">
  <div class="arch-label h-indigo"><span>Moonproof Rust Core</span><span>35 Crates · Strict CI Boundary Gates</span></div>
  <div class="grid grid-cols-7 gap-1.5">
    <div class="arch-node"><div class="arch-node-title">compact-lift</div><div class="arch-node-sub">OXC JS → IR</div></div>
    <div class="arch-node"><div class="arch-node-title">runtime</div><div class="arch-node-sub">IR VM · Tracer</div></div>
    <div class="arch-node"><div class="arch-node-title">simulator</div><div class="arch-node-sub">Fuzz · Audit</div></div>
    <div class="arch-node"><div class="arch-node-title">contracts</div><div class="arch-node-sub">Profile · Deploy</div></div>
    <div class="arch-node"><div class="arch-node-title">wallet</div><div class="arch-node-sub">HD · Shield · Dust</div></div>
    <div class="arch-node"><div class="arch-node-title">prover</div><div class="arch-node-sub">ZKIR v2/v3 · S3</div></div>
    <div class="arch-node"><div class="arch-node-title">clients</div><div class="arch-node-sub">Indexer · subxt</div></div>
  </div>
</div>

<div class="arch-arrow">▼</div>

<div class="arch-bar" style="background: rgba(79, 70, 229, 0.25); border: 1px solid rgba(129, 140, 248, 0.55); color: #e0e7ff;">
  <code>crates/ledger</code> — Isolated Dual Ledger 8 &amp; 9 Facade (<code>xtask check-ledger-boundary</code>)
</div>

<div class="arch-arrow">▼</div>

<div class="arch-bar" style="background: rgba(15, 23, 42, 0.85); border: 1px solid rgba(94, 234, 212, 0.45); color: #99f6e4;">
  Official Crates: <code>midnight-ledger</code> (v8/v9) · <code>zswap</code> · <code>onchain-runtime</code> · <code>zkir</code> (v2/v3) · <code>proofs</code>
</div>

<!--
Every layer has hard CI guardrails: check-ledger-boundary prevents direct midnight-* imports outside crates/ledger; check-runtime-boundary enforces the <800KB WASM gzip cap; check-debug-secrets prevents secret leaks in Debug logs; Fat-LTO and PGO optimize release binaries.
-->

---
layout: default
---

# Zero-Fork Engine: Stock `compactc` + 3-Way Parity

<div class="subtitle">No compiler fork required — byte-for-byte conformance proved on every CI run</div>

```mermaid
flowchart LR
  SRC["Stock compactc 0.36\ncontract/index.js"] --> OXC["moonproof-compact-lift\nOXC Zero-Clone AST"]
  OXC --> IR["Canonical\nruntime-ir.cbor"]
  IR --> EXEC["IrExecutable\nRust Interpreter"]
  UP["Upstream\ncompact-runtime@0.21"] --> DIFF{"3-Way Oracle\n14 Contracts · 0.6s"}
  EXEC --> DIFF
  FORK["Optional Fork IR"] --> DIFF

  style DIFF fill:#064e3b,stroke:#34d399,color:#ecfdf5
  style OXC fill:#1e1b4b,stroke:#818cf8,color:#e0e7ff
```

<div class="grid grid-cols-3 gap-4 mt-5">
  <div class="card-sm t-teal">
    <div class="card-h h-teal">Exact Byte Parity</div>
    <div class="body"><code>ContractState</code>, <code>AlignedValue</code>, transcripts, <code>ZswapLocalState</code> &amp; reverts.</div>
  </div>
  <div class="card-sm t-emerald">
    <div class="card-h h-emerald">Caught Real Bug #1</div>
    <div class="body">Caught <code>Uint8Array</code> → hex degradation in <code>vault::withdraw</code> on first run.</div>
  </div>
  <div class="card-sm t-indigo">
    <div class="card-h h-indigo">Full Ledger 9 &amp; 0.36</div>
    <div class="body">Foreign curves, cross-contract calls, <code>blockTimeGt</code>, MIP-0003 ECDSA, ZKIR v3.</div>
  </div>
</div>

<!--
Moonproof lifts stock upstream compactc's index.js using OXC directly into canonical runtime-ir.cbor — zero compiler fork needed. Our 3-way differential harness executes upstream compact-runtime, fork IR, and lifted IR across 14 real contracts in 0.6 seconds so semantic drift is impossible.
-->

---
layout: default
---

# Official JS Stack vs. Moonproof

<div class="mt-3">

| Dimension | Official `@midnight-ntwrk/*` | **Moonproof** |
|---|---|---|
| **Runtime** | TypeScript + WASM | **Native Rust** + NAPI-RS + 532 KB WASM |
| **Languages** | JS / TS only | **9 Languages** (Rust, TS, Dart, Swift, Kotlin, Py, Go, C#, Rb) |
| **Proving** | External Docker HTTP server | **In-process native prover** + compat HTTP (`:6300`) + fallback |
| **Local Dev &amp; IDE** | Docker (6s slots) · basic syntax | **ms Simulator** + **Zero-Docker Devnet** + **LSP/fmt** + **Playground** |
| **Debugging &amp; ZK** | Manual logs · late failures | **`-vvv` Traces** · **`PrivacyAudit`** · **`k` / 5D / DUST Profiler** |
| **Deploys &amp; Deps** | Manual scripts · `node_modules` | **Auto `incremental = true`** · atomic `--resume` · **Node-free `pkg`** |
| **Wallets** | Browser extension only | **Flutter iOS / Android / Desktop** + local proving + `LedgerSigner` |

</div>

<!--
Moonproof isn't an incompatible island — it speaks every official Midnight wire protocol, GraphQL v4 + deflate WS, Substrate unsigned extrinsics, ZKIR v2/v3, and dApp Connector 4.1.
-->

---
layout: default
---

# Zero Lock-In: 1-Line JS Drop-In or Native Rust

<div class="grid grid-cols-2 gap-5 mt-3">

<div>
<div class="text-xs font-bold uppercase tracking-wider text-cyan-300 mb-2">Existing midnight-js 5 App (1-Line Swap)</div>

```ts
import {
  FallbackProofProvider,
  localProvingProvider,
  httpClientProvingProvider,
  createProofProvider,
} from "@moonproof/sdk";

// Local native Halo2 prover + HTTP fallback
const proving = new FallbackProofProvider(
  localProvingProvider(zkConfig),
  httpClientProvingProvider(":6300", zkConfig),
);
const prover = createProofProvider(proving);
```
</div>

<div>
<div class="text-xs font-bold uppercase tracking-wider text-indigo-300 mb-2">Native Rust (Same Code: Simulator ↔ Preprod)</div>

```rust
use moonproof::prelude::*;
use crate::contracts::identity::IdentityClient;

let client = Client::network(Network::preprod())
    .with_wallet_keystore("ops", &pass)
    .with_local_prover() // zero sidecar!
    .connect().await?;

let reg = IdentityClient::connect(
    &client, addr, witnesses,
).await?;
let state = reg.ledger().await?; // typed struct
```
</div>

</div>

<div class="callout mt-5">
  Existing JS teams accelerate proving with <strong>zero migration risk</strong>. Rust &amp; polyglot teams depend on <strong>one umbrella package</strong> with zero Node.js sidecars.
</div>

<!--
Left: an existing midnight-js 5 app gets native NAPI proving with automatic remote fallback and built-in S3 ZSwap/Dust key resolution. Right: one moonproof crate replaces 9 internal crates and runs the exact same typed contract code against either the in-process simulator or live chain.
-->

---
layout: default
---

# Getting Started: Zero to Deployed in 6 Steps

<div class="subtitle">One published CLI — complete end-to-end dApp lifecycle from scaffold to verified on-chain call</div>

<div class="grid grid-cols-2 gap-4 mt-2">

<div class="flex flex-col gap-2.5">
  <div class="card-sm t-indigo">
    <div class="card-h h-indigo text-xs uppercase tracking-wider mb-1">1. Install &amp; Scaffold</div>
<pre class="term"><span class="hi">curl</span> -sSfL https://get.moonproof.dev | sh
<span class="hi">moonproof init</span> my-counter --language rust &amp;&amp; cd my-counter</pre>
  </div>
  <div class="card-sm t-teal">
    <div class="card-h h-teal text-xs uppercase tracking-wider mb-1">2. Packages, Compile &amp; Codegen</div>
<pre class="term"><span class="hi">moonproof pkg add</span> oz --npm @openzeppelin/compact-contracts \
  --version 0.3.0-alpha.2 &amp;&amp; <span class="hi">moonproof build</span></pre>
  </div>
  <div class="card-sm t-amber">
    <div class="card-h h-amber text-xs uppercase tracking-wider mb-1">3. Test, Privacy Audit &amp; Profile</div>
<pre class="term"><span class="hi">moonproof test</span> -vvv --privacy-audit &amp;&amp; <span class="hi">moonproof audit</span>
<span class="hi">moonproof profile</span> &amp;&amp; <span class="hi">moonproof profile</span> --check</pre>
  </div>
</div>

<div class="flex flex-col gap-2.5">
  <div class="card-sm t-cyan">
    <div class="card-h h-cyan text-xs uppercase tracking-wider mb-1">4. Local Devnet &amp; Funded Wallet</div>
<pre class="term"><span class="hi">moonproof dev start</span>
<span class="hi">moonproof wallet new</span> dev &amp;&amp; <span class="hi">moonproof faucet</span> --wallet dev</pre>
  </div>
  <div class="card-sm t-emerald">
    <div class="card-h h-emerald text-xs uppercase tracking-wider mb-1">5. Deploy &amp; Verify On-Chain</div>
<pre class="term"><span class="hi">moonproof deploy</span> --wait finalized  <span class="dim"># atomic journal</span>
<span class="hi">moonproof verify</span> counter           <span class="dim"># ✓ 1 circuit matches</span></pre>
  </div>
  <div class="card-sm t-violet">
    <div class="card-h h-violet text-xs uppercase tracking-wider mb-1">6. Call &amp; Read Live State</div>
<pre class="term"><span class="hi">moonproof contract call</span> counter increment --wallet dev
<span class="hi">moonproof contract read</span> counter round  <span class="ok"># counter.round = 1</span></pre>
  </div>
</div>

</div>

<div class="flex justify-center items-center gap-2 mt-3.5 text-xs">
  <span class="chip chip-indigo">1. Scaffold</span><span class="text-slate-500">→</span>
  <span class="chip chip-teal">2. Build &amp; Codegen</span><span class="text-slate-500">→</span>
  <span class="chip chip-amber">3. Test &amp; Profile</span><span class="text-slate-500">→</span>
  <span class="chip">4. Local Devnet</span><span class="text-slate-500">→</span>
  <span class="chip chip-teal">5. Deploy &amp; Verify</span><span class="text-slate-500">→</span>
  <span class="chip chip-indigo">6. Call Live</span>
</div>

<!--
Here is the entire end-to-end developer journey on a single slide once published. Notice there is zero Node.js setup, zero Docker compose wrangling, and zero manual key or address wiring: install the single binary, scaffold in any of the 9 languages, pull OpenZeppelin Compact dependencies, test in milliseconds with traces and privacy auditing, profile Halo2 k and DUST fees, start the local devnet, fund an encrypted wallet, deploy with automatic incremental passes, verify VKs, and call live contracts.
-->

---
layout: default
---

# Fast Inner Loop: Traces, Fuzzing &amp; Privacy Audit

<div class="grid grid-cols-12 gap-5 mt-4">

<div class="col-span-7">
<pre class="term"><span class="hi">$ moonproof test -vvv --fuzz 256 --privacy-audit</span>
<span class="pur">├─</span> <span class="hi">predicate_registry::attestAgeGte</span>(minAge=18)
<span class="pur">│  ├─</span> witness <span class="ok">getBirthYear</span>() → <span class="dim">1994n</span>
<span class="pur">│  ├─</span> cross-call <span class="hi">trust_registry::isIssuerActive</span>()
<span class="pur">│  │  └─</span> ledger <span class="dim">Map.lookup(issuers)</span> → <span class="ok">Active</span>
<span class="pur">│  └─</span> <span class="ok">[OK]</span> ops=6 · witnesses=2 · leaks=<span class="ok">0</span>
<span class="pur">└─</span> <span class="hi">timelock::withdraw</span>(tblock=100)
   <span class="pur">└─</span> <span class="err">[REVERT]</span> <span class="warn">"deadline not reached"</span></pre>
</div>

<div class="col-span-5 flex flex-col gap-3">
  <div class="card t-rose">
    <div class="card-h h-rose">Automated <code>PrivacyAudit</code></div>
    <div class="body">Fails CI if any private witness leaks into <code>publicTranscript</code> (with explicit allowlists).</div>
  </div>
  <div class="card t-teal">
    <div class="card-h h-teal">Foundry-Style Cheatcodes</div>
    <div class="body"><code>warp</code>, <code>roll</code>, <code>deal</code>, <code>prank</code>, <code>proptest</code> fuzzing &amp; <code>lcov</code> IR line coverage — zero overhead when off.</div>
  </div>
</div>

</div>

<!--
Everything runs in-process at millisecond speed across both Cargo and Bun/Vitest test runners. Partial traces are preserved right up to the exact assert revert frame, and the interpreter itself audits every witness observation for unintended public disclosure.
-->

---
layout: default
---

# ZK &amp; Fee Intelligence: `moonproof profile`

<div class="grid grid-cols-12 gap-5 mt-4">

<div class="col-span-7">
<pre class="term"><span class="hi">$ moonproof profile --contract predicate_registry --check</span>
<span class="hi">Circuits (13):</span>
  circuit        k   rows / 2^k      util    headroom    pk
  attestAgeGte  14  16,356 / 16,384 <span class="err">99.8%!</span>    <span class="err">28 rows</span> 1.4MB
  attestRange   15  18,904 / 32,768  57.7%  13,864 rw 2.8MB
<span class="dim">───────────────────────────────────────────────────────────</span>
<span class="hi">5D Deploy Budget (real midnight-ledger SyntheticCost):</span>
  Single tx  : <span class="warn">NO → 3 txs (1 deploy + 2 maintenance)</span>
  Bottleneck : <span class="err">bytes_written (242% of node cap)</span>
  tx_bytes   : 58 KB / 786 KB (7.4%)
  DUST fee   : <span class="ok">exact tx.fees_with_margin(&amp;params)</span></pre>
</div>

<div class="col-span-5 flex flex-col gap-3">
  <div class="card t-amber">
    <div class="card-h h-amber">Catch <code>2^k</code> Cliffs Early</div>
    <div class="body">1 extra constraint doubles client proving time, key size &amp; mobile RAM. Caught <strong>28-row</strong> cliff on OwlID!</div>
  </div>
  <div class="card t-indigo">
    <div class="card-h h-indigo">Deterministic CI Gate</div>
    <div class="body"><code>.moonproof-profile --check</code> blocks PRs that bump <code>k</code>, add deploy passes, or regress DUST fees.</div>
  </div>
</div>

</div>

<!--
Every number comes straight from midnight-ledger and midnight-zkir — zero invented heuristics. Teams see exact 5D SyntheticCost bottlenecks (where bytes_written overflows at just 7% of the byte limit) and real DUST Specks offline or against live network parameters.
-->

---
layout: default
---

# Packages, 9-Language Codegen &amp; Incremental Deploys

<div class="grid grid-cols-3 gap-4 mt-4">

<div>
<div class="text-xs font-bold uppercase tracking-wider text-teal-300 mb-2">1. Node-Free <code>moonproof pkg</code></div>

```toml
[dependencies]
openzeppelin = {
  git = ".../compact-contracts",
  tag = "v0.3.0-alpha.2",
  subdir = "contracts/src"
}
```

<div class="card-sm t-teal mt-2.5">
  <div class="body mt-0">Native <code>--compact-path</code>, <code>moonproof.lock</code> SHA-256, pragma checks. Zero <code>node_modules</code>.</div>
</div>
</div>

<div>
<div class="text-xs font-bold uppercase tracking-wider text-indigo-300 mb-2">2. 9-Language Codegen</div>

```toml
[[codegen.targets]]
lang = "rust"
out  = "crates/app/contracts"

[[codegen.targets]]
lang = "dart"   # + swift, ts,
out  = "apps/wallet/contracts"
```

<div class="card-sm t-indigo mt-2.5">
  <div class="body mt-0">Rust, TS, Dart, Swift, Kotlin, Python, Go, C#, Ruby — clash-checked &amp; lossless <code>u128</code>.</div>
</div>
</div>

<div>
<div class="text-xs font-bold uppercase tracking-wider text-cyan-300 mb-2">3. Crash-Safe Deploy</div>

```toml
[contracts.identity]
depends_on  = ["trust"]
incremental = true

[contracts.identity.args]
owner = "@wallet"
trust = "@contract:trust"
```

<div class="card-sm t-cyan mt-2.5">
  <div class="body mt-0">Auto multi-pass VK packing, atomic journal, dep-failure gating &amp; <code>--resume</code>.</div>
</div>
</div>

</div>

<!--
One declarative moonproof.toml replaces npm scripts, copy-pasted OpenZeppelin contracts, hand-written FFI wrappers, and brittle deploy scripts. Incremental deploy automatically bin-packs verifier keys across 1 deploy + N maintenance transactions using Midnight's Contract Maintenance Authority.
-->

---
layout: default
---

# IDE, Zero-Docker Devnet &amp; Browser Playground

<div class="subtitle">From first 5 seconds in the browser to daily coding — zero Docker daemon, zero mocks</div>

<div class="grid grid-cols-3 gap-4 mt-4">

<div class="card t-cyan">
  <div class="card-h h-cyan"><code>lsp</code> · <code>fmt</code> · <code>fixup</code></div>
  <ul class="tight-list">
    <li>Official <code>tree-sitter-compact</code> AST</li>
    <li>Live <code>compactc --skip-zk</code> diagnostics</li>
    <li>Pinned <code>format-compact</code> &amp; <code>fixup-compact</code></li>
    <li>CodeLens for <code>test</code> &amp; <code>profile</code></li>
  </ul>
</div>

<div class="card t-indigo">
  <div class="card-h h-indigo">Zero-Docker Devnet</div>
  <ul class="tight-list">
    <li>Native Rust node + SQLite indexer</li>
    <li>Embedded prover on <code>:6300</code></li>
    <li>Full Substrate WS + GraphQL v4</li>
    <li><strong>Instant</strong> SQLite snapshot / reset</li>
  </ul>
</div>

<div class="card t-teal">
  <div class="card-h h-teal">Zero-Mock Playground</div>
  <ul class="tight-list">
    <li>Real 532 KB <code>@moonproof/runtime</code> WASM</li>
    <li>Isolated Wallet Worker (mainnet safe)</li>
    <li>CodeMirror 6 + live IR execution</li>
    <li>Auto-generated <code>CallForm</code> UI</li>
  </ul>
</div>

</div>

<!--
Notice the principle across all three: zero toy regexes and zero mocked runtimes. The LSP wraps official compactc and tree-sitter; the Zero-Docker devnet runs native Rust binaries with instant directory-clone snapshots; the Browser Playground executes real runtime-ir.cbor inside our 532 KB WASM bundle.
-->

---
layout: default
---

# Native Mobile &amp; Desktop Wallet With Local Proving

<div class="mt-3">

| Wallet | Stack | Mobile | Desktop | Built-In Local ZK Proving |
|---|---|---|---|---|
| Lace | Browser Extension (React + WASM) | <span class="b-no">No</span> | Browser only | <span class="b-no">No (external server)</span> |
| MetaMask / Phantom | React Native + Ext | <span class="b-yes">Yes</span> | Browser ext | <span class="b-no">N/A</span> |
| Cake Wallet | Flutter + CLI subprocess | <span class="b-yes">Yes</span> | <span class="b-yes">Yes</span> | <span class="b-no">No</span> |
| **Moonproof Wallet** | **Flutter + Rust (<code>moonproof_sdk</code>)** | <span class="b-yes">iOS · Android</span> | <span class="b-yes">macOS · Win · Linux</span> | <span class="b-yes">Yes (In-Process Halo2)</span> |

</div>

<div class="grid grid-cols-3 gap-4 mt-5">
  <div class="card-sm t-teal">
    <div class="card-h h-teal">Reactive Sync</div>
    <div class="body">Multiplexed Rust indexer WS streams → Dart <code>Stream&lt;SyncEvent&gt;</code>.</div>
  </div>
  <div class="card-sm t-indigo">
    <div class="card-h h-indigo">Hardware &amp; Security</div>
    <div class="body">Argon2id + OS Keychain + shared <code>redb</code> + <code>LedgerSigner</code> (USB/BLE).</div>
  </div>
  <div class="card-sm t-emerald">
    <div class="card-h h-emerald">dApp Connector 4.1</div>
    <div class="body">Loopback HTTP (<code>:6301</code>) &amp; mobile deep-links (<code>moonproof://</code>).</div>
  </div>
</div>

<!--
No production ZK wallet ships in-process proving today. Moonproof's Flutter SDK and reference wallet embed ProverEngine natively with lazy SRS downloads — so mobile and desktop users never trust a third-party proof server with private witnesses.
-->

---
layout: default
---

# Production Proof: The OwlID Migration

<div class="subtitle">Real verified git metrics from migrating <code>OwlID</code> (<code>feat/moonproof-migration</code>) on Ledger 9</div>

<div class="grid grid-cols-4 gap-3.5 mt-3">
  <div class="kpi">
    <div class="kpi-val rose">-8,286</div>
    <div class="kpi-label">LOC Deleted</div>
    <div class="kpi-sub">Killed Node sidecar</div>
  </div>
  <div class="kpi">
    <div class="kpi-val indigo">-1,784</div>
    <div class="kpi-label">Boilerplate Cut</div>
    <div class="kpi-sub">9 crates → 1 dep</div>
  </div>
  <div class="kpi">
    <div class="kpi-val">10 → 3</div>
    <div class="kpi-label">Contracts</div>
    <div class="kpi-sub">-18,217 net LOC</div>
  </div>
  <div class="kpi">
    <div class="kpi-val amber">3 Apps</div>
    <div class="kpi-label">From 1 Manifest</div>
    <div class="kpi-sub">Rust · Swift · Flutter</div>
  </div>
</div>

<div class="grid grid-cols-2 gap-4 mt-4">
  <div class="card t-rose">
    <div class="card-h h-rose">Before (Official JS Stack)</div>
    <ul class="tight-list">
      <li>Separate Node.js HTTP/SSE <code>midnight-sidecar</code> container</li>
      <li>10 artificially split contracts to dodge deploy limits</li>
      <li>Web-only wallet — zero native mobile/macOS proving</li>
    </ul>
  </div>
  <div class="card t-emerald">
    <div class="card-h h-emerald">After (Moonproof)</div>
    <ul class="tight-list">
      <li>In-process Rust <code>owl-midnight</code> + millisecond simulator tests</li>
      <li>3 Compact 0.36 contracts + auto 3-tx incremental deploy</li>
      <li>Native <strong>macOS SwiftUI</strong> + <strong>Flutter iOS/Android/Web</strong> wallets</li>
    </ul>
  </div>
</div>

<!--
These numbers come straight from OwlID's git log: deleting packages/midnight-sidecar and Dockerfile.sidecar removed 8,286 lines and an entire container tier; consolidating 10 contracts into 3 removed 18,217 net lines; and one moonproof.toml now drives Rust backend services, a native macOS SwiftUI wallet, and cross-platform Flutter Holder & Verifier apps.
-->

---
layout: default
---

# Web3 Gold-Standard Parity for Midnight

<div class="mt-3">

| Proven Pattern | Best-in-Class Reference | Moonproof for Midnight |
|---|---|---|
| **In-process VM + cheats + fuzz** | Foundry Anvil · LiteSVM · Aztec TXE | `moonproof-simulator` (`warp`, `prank`, `proptest`, `lcov`) |
| **Execution traces + privacy gate** | Foundry `-vvv` · *(ZK-native)* | IR call trees (even on revert) + `PrivacyAudit` |
| **Cost regression snapshots** | Foundry `forge snapshot` | `moonproof profile` (`k` cliffs, 5D budget, DUST) |
| **Crash-safe resumable deploys** | Hardhat Ignition · Sui `Move.lock` | Sans-I/O `DeployMachine` + `incremental = true` |
| **Env-agnostic scripts &amp; aliases** | `cw-orchestrator` · Stellar CLI | Single `Client` + `@wallet` / `@contract` aliases |
| **Compiler LSP &amp; Zero-Mock Web** | `rust-analyzer` · Remix | `moonproof lsp/fmt` + 532 KB WASM Playground |

</div>

<!--
We benchmarked against the frameworks that won EVM, Solana, Aztec, CosmWasm, and Stellar. Moonproof brings all of those table-stakes workflows natively to Midnight — plus ZK-specific tools like 5D SyntheticCost profiling and witness privacy auditing.
-->

---
layout: default
---

# Partnering With Midnight &amp; Live Demo

<div class="grid grid-cols-12 gap-5 mt-4">

<div class="col-span-6 card t-teal">
  <div class="card-h h-teal">4 Ways We Can Amplify Each Other</div>
  <ul class="tight-list mt-3">
    <li><strong>Standardize Compiler IR:</strong> Official <code>compactc</code> IR removes JS-lifting work for all non-JS ecosystems.</li>
    <li><strong>Fast Local Sealing:</strong> Optional instant-seal / configurable dev slot time in <code>midnight-node</code> cuts CI latency 10×.</li>
    <li><strong>Shared RC Conformance:</strong> Run our 3-way conformance suite against upstream release candidates pre-fork.</li>
    <li><strong>Polyglot &amp; Mobile Track:</strong> Co-promote Rust, Flutter, Swift &amp; Kotlin SDKs across Midnight docs &amp; grants.</li>
  </ul>
</div>

<div class="col-span-6 flex flex-col justify-between">
<div class="card t-indigo">
  <div class="card-h h-indigo">Live Demo Menu</div>
  <ul class="tight-list mt-2.5">
    <li><strong><code>moonproof profile</code></strong> on OwlID (99.8% <code>k</code> cliff + 3-tx plan)</li>
    <li><strong><code>moonproof test -vvv</code></strong> with live <code>PrivacyAudit</code> &amp; reverts</li>
    <li><strong>3-way conformance</strong> across 14 contracts in ~0.6s</li>
    <li><strong>OwlID native apps:</strong> Flutter iOS/macOS &amp; SwiftUI wallets</li>
  </ul>
</div>

<div class="callout mt-4">
  <strong>Open-source (MIT / Apache-2.0)</strong> · <code>github.com/salamaashoush/moonproof</code><br/>
  Zero protocol divergence. Built to grow the entire Midnight ecosystem.
</div>
</div>

</div>

<!--
Thank you! Happy to jump straight into a live demo — running moonproof profile on OwlID, moonproof test -vvv with the privacy auditor, our 3-way conformance suite, or the native Flutter and SwiftUI wallets — and discuss how we can collaborate directly with the Midnight team.
-->
