import { Link } from '@rspress/core/theme';

const TOP_INPUTS = [
  { label: 'Compact & MoonIr', sub: '.compact · contract.mpir · OXC lifter' },
  { label: 'Wallet Stack & Apps', sub: 'React · Shadow DOM · Flutter · MV3' },
  { label: 'Playground & Editors', sub: '3-Worker IDE · 20-cap LSP · VS Code · Zed' },
  { label: '9 Language SDKs', sub: 'Rust · TS · Py · Go · Kt · Swift · C# · Rb · Dart' },
];

const CORE_PILLS = [
  'MoonVM',
  'ZKIR v3.2',
  'ProverEngine',
  'Wallet & Keystore',
  'Simulator & Auditor',
];

const BOTTOM_TARGETS = [
  {
    name: 'Local Simulator & Devnet',
    badge: 'In-Process · Bollard',
    detail: 'Zero-Docker SimWorld with 7-ADT diffs plus warm-cache Bollard sandboxes.',
    primary: true,
  },
  {
    name: 'Proof & Wallet Servers',
    badge: '11 + 14 Routes',
    detail: 'Native Halo2 ProverEngine (:6300, 32-LRU) and HTTP Wallet Server (:6310).',
    primary: false,
  },
  {
    name: 'Midnight L8 & L9 Networks',
    badge: 'Preprod · Mainnet',
    detail: 'Indexer v4 (9 WS streams + Blockfrost), DAG deployer, and crash-safe journals.',
    primary: false,
  },
  {
    name: 'Browser WASM & MV3 Extension',
    badge: 'CAIP-372 · WASM',
    detail: '3-worker Playground runtime, zero-key Chrome MV3 relay, and Universal QR.',
    primary: false,
  },
];

export function ArchitectureDiagram() {
  return (
    <section className="mp-section mp-section-alt" id="architecture">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">Full-Platform Rust Architecture</span>
          <h2 className="mp-section-title">
            One Rust core powering wallets, playgrounds, provers, simulation, and
            every SDK.
          </h2>
          <p className="mp-section-desc">
            Every surface—from browser WASM playgrounds, React wallet kits, and
            5-platform apps to high-throughput Halo2 proving, privacy auditing,
            and 9-language SDKs—runs on the same verified Moonproof Rust core.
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
              <span className="mp-arch-core-tag">MOONPROOF CORE</span>
              <h3 className="mp-arch-core-title">
                <code>MoonVM</code> · Direct <code>ZKIR v3.2</code> ·{' '}
                <code>ProverEngine</code> · Wallet &amp; Keystore · Simulator &amp;
                Auditor
              </h3>
              <p className="mp-arch-core-sub">
                3-way differential conformance across 16 fixtures guarantees
                bit-identical Ledger 8 &amp; 9 behavior across native binaries,
                HTTP daemons, 9 host SDKs, and browser WASM workers.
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
          <Link href="/wallet/wallet-server" className="mp-inline-link">
            HTTP Wallet Server API (14 routes)
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
