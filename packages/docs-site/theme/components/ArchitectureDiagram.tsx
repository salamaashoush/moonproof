import { Link } from '@rspress/core/theme';

const TOP_INPUTS = [
  { label: 'Compact Contracts', sub: '.compact · contract.mpir · index.js' },
  { label: '9 Language SDKs', sub: 'Rust · TS · Py · Go · Kt · Swift · C# · Rb · Dart' },
  { label: 'moonproof CLI & LSP', sub: '32 commands · VS Code · Zed' },
  { label: 'AI Agents & MCP', sub: '6 atomic MCP tools · Compact Skills' },
];

const CORE_PILLS = [
  'MoonIr (.mpir v3)',
  'MoonVM Register Bytecode',
  'Direct ZKIR v3.2 Compiler',
  'SimWorld & InvariantDriver',
  'MP001–MP005 Privacy Auditor',
];

const BOTTOM_TARGETS = [
  {
    name: 'Local Ledger 9 Simulator',
    badge: 'In-Process',
    detail: 'Zero-Docker SimWorld with snapshots, cheatcodes, and state diffs.',
    primary: true,
  },
  {
    name: 'Halo2 Proof Server',
    badge: '11 Routes',
    detail: 'Native HTTP proof server and local proving backend with k-reduction.',
    primary: false,
  },
  {
    name: 'Live Midnight Networks',
    badge: 'Preprod · Mainnet',
    detail: 'Sans-I/O DAG deployer, incremental VK passes, and crash-safe journals.',
    primary: false,
  },
  {
    name: 'Playground & Wallet',
    badge: 'WASM + Keystore',
    detail: 'Browser WASM runtime, web playground, and universal wallet CLI.',
    primary: false,
  },
];

export function ArchitectureDiagram() {
  return (
    <section className="mp-section mp-section-alt" id="architecture">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">Unified Rust Architecture</span>
          <h2 className="mp-section-title">
            One MoonIr core powering simulation, ZKIR, audits, and every SDK.
          </h2>
          <p className="mp-section-desc">
            Every Compact contract loads into <code>MoonIr</code> from either
            direct <code>contract.mpir</code> artifacts or lifted stock{' '}
            <code>contract/index.js</code>. From there, one Rust core executes
            bytecode, compiles ZKIR v3.2, audits privacy, and serves all 9 host
            languages.
          </p>
        </div>

        <div className="mp-arch-shell">
          <div className="mp-arch-tier mp-arch-tier-top">
            {TOP_INPUTS.map((node) => (
              <div key={node.label} className="mp-arch-node">
                <div className="mp-arch-node-title">{node.label}</div>
                <div className="mp-arch-node-sub">{node.sub}</div>
              </div>
            ))}
          </div>

          <div className="mp-arch-connectors" aria-hidden="true">
            <svg
              viewBox="0 0 1000 54"
              preserveAspectRatio="none"
              className="mp-arch-svg"
              aria-hidden="true"
            >
              <defs>
                <linearGradient
                  id="mp-flow-grad"
                  x1="0%"
                  y1="0%"
                  x2="100%"
                  y2="100%"
                >
                  <stop offset="0%" stopColor="#818cf8" />
                  <stop offset="100%" stopColor="#2dd4bf" />
                </linearGradient>
              </defs>
              <path
                d="M 125 0 C 125 30, 455 18, 455 54"
                className="mp-arch-path"
              />
              <path
                d="M 375 0 C 375 26, 485 22, 485 54"
                className="mp-arch-path"
              />
              <path
                d="M 625 0 C 625 26, 515 22, 515 54"
                className="mp-arch-path"
              />
              <path
                d="M 875 0 C 875 30, 545 18, 545 54"
                className="mp-arch-path"
              />
              <path
                d="M 125 0 C 125 30, 455 18, 455 54"
                className="mp-arch-pulse"
              />
              <path
                d="M 375 0 C 375 26, 485 22, 485 54"
                className="mp-arch-pulse mp-arch-pulse-delay-1"
              />
              <path
                d="M 625 0 C 625 26, 515 22, 515 54"
                className="mp-arch-pulse mp-arch-pulse-delay-2"
              />
              <path
                d="M 875 0 C 875 30, 545 18, 545 54"
                className="mp-arch-pulse mp-arch-pulse-delay-3"
              />
            </svg>
          </div>

          <div className="mp-arch-core">
            <div>
              <span className="mp-arch-core-tag">MOONPROOF RUST CORE</span>
              <h3 className="mp-arch-core-title">
                <code>MoonIr</code> Engine · Bytecode VM · Direct ZKIR v3.2 ·
                Simulator &amp; Privacy
              </h3>
              <p className="mp-arch-core-sub">
                3-way differential conformance across 16 compiled fixtures
                ensures identical Ledger 9 state transitions between MoonVM,
                direct artifacts, and lifted stock output.
              </p>
            </div>
            <div className="mp-arch-pills">
              {CORE_PILLS.map((pill) => (
                <span key={pill} className="mp-arch-pill">
                  {pill}
                </span>
              ))}
            </div>
          </div>

          <div className="mp-arch-connectors" aria-hidden="true">
            <svg
              viewBox="0 0 1000 54"
              preserveAspectRatio="none"
              className="mp-arch-svg"
              aria-hidden="true"
            >
              <defs>
                <linearGradient
                  id="mp-flow-grad-bottom"
                  x1="0%"
                  y1="0%"
                  x2="100%"
                  y2="100%"
                >
                  <stop offset="0%" stopColor="#818cf8" />
                  <stop offset="100%" stopColor="#2dd4bf" />
                </linearGradient>
              </defs>
              <path
                d="M 455 0 C 455 30, 125 18, 125 54"
                className="mp-arch-path"
              />
              <path
                d="M 485 0 C 485 26, 375 22, 375 54"
                className="mp-arch-path"
              />
              <path
                d="M 515 0 C 515 26, 625 22, 625 54"
                className="mp-arch-path"
              />
              <path
                d="M 545 0 C 545 30, 875 18, 875 54"
                className="mp-arch-path"
              />
              <path
                d="M 455 0 C 455 30, 125 18, 125 54"
                className="mp-arch-pulse mp-arch-pulse-bottom"
              />
              <path
                d="M 485 0 C 485 26, 375 22, 375 54"
                className="mp-arch-pulse mp-arch-pulse-bottom mp-arch-pulse-delay-1"
              />
              <path
                d="M 515 0 C 515 26, 625 22, 625 54"
                className="mp-arch-pulse mp-arch-pulse-bottom mp-arch-pulse-delay-2"
              />
              <path
                d="M 545 0 C 545 30, 875 18, 875 54"
                className="mp-arch-pulse mp-arch-pulse-bottom mp-arch-pulse-delay-3"
              />
            </svg>
          </div>

          <div className="mp-arch-tier mp-arch-tier-bottom">
            {BOTTOM_TARGETS.map((target) => (
              <div
                key={target.name}
                className={`mp-arch-target${target.primary ? ' is-primary' : ''}`}
              >
                <div className="mp-arch-target-top">
                  <span className="mp-arch-target-name">{target.name}</span>
                  <span className="mp-arch-target-badge">{target.badge}</span>
                </div>
                <p className="mp-arch-target-detail">{target.detail}</p>
              </div>
            ))}
          </div>
        </div>

        <div className="mp-arch-footer">
          <Link href="/reference/architecture" className="mp-inline-link">
            Read Architecture &amp; Conformance
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/reference/proof-server" className="mp-inline-link">
            HTTP Proof Server API (11 routes)
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
