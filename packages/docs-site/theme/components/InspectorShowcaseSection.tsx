import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { INSPECTOR_TABS, type InspectorTab } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const INSPECTOR_TAB_IDS = INSPECTOR_TABS.map((t) => t.id);

const STATE_DIFF_ROWS = [
  {
    field: 'total',
    kind: 'modified',
    before: '0',
    after: '250',
  },
  {
    field: 'depositors[alice]',
    kind: 'added',
    before: '—',
    after: '250',
  },
  {
    field: 'lastDepositRound',
    kind: 'modified',
    before: '0',
    after: '1',
  },
];

const PROFILER_ROWS = [
  {
    circuit: 'deposit',
    k: '13',
    rows: '5,812 / 8,192',
    pct: 71,
    dust: '0.0042',
    status: 'ok' as const,
  },
  {
    circuit: 'withdraw',
    k: '14',
    rows: '14,190 / 16,384',
    pct: 87,
    dust: '0.0089',
    status: 'warn' as const,
  },
  {
    circuit: 'verifySig',
    k: '14',
    rows: '11,240 / 16,384',
    pct: 69,
    dust: '0.0071',
    status: 'ok' as const,
  },
];

const AUDIT_RULES = [
  { id: 'MP001', hit: true, status: '1 hit' },
  { id: 'MP002', hit: false, status: 'clean' },
  { id: 'MP003', hit: false, status: 'clean' },
  { id: 'MP004', hit: false, status: 'clean' },
  { id: 'MP005', hit: false, status: 'clean' },
];

const SHRUNK_SEQUENCE = [
  { step: '1', call: 'deposit(amount=10)', delta: 'total: 0 -> 10', bad: false },
  { step: '2', call: 'deposit(amount=10)', delta: 'total: 10 -> 20', bad: false },
  {
    step: '3',
    call: 'deposit(amount=9)',
    delta: 'total: 20 -> 29 (violates <= 25)',
    bad: true,
  },
];

function InspectorTelemetry({ id }: { id: InspectorTab['id'] }) {
  if (id === 'diffs') {
    return (
      <div className="mp-telemetry-panel">
        <div className="mp-telemetry-bar">
          <span className="mp-telemetry-title">State Diff &amp; ZKIR Report</span>
          <span className="mp-telemetry-pill is-pass">
            ZKIR v3.2 PASS · 3 field changes
          </span>
        </div>

        <div className="mp-telemetry-body">
          <div className="mp-diff-table">
            <div className="mp-diff-row mp-diff-head">
              <span>Ledger Field</span>
              <span>Kind</span>
              <span>Before</span>
              <span>After</span>
            </div>
            {STATE_DIFF_ROWS.map((row) => (
              <div key={row.field} className="mp-diff-row">
                <span className="mp-diff-field">{row.field}</span>
                <span
                  className={`mp-diff-kind${row.kind === 'added' ? ' is-added' : ''}`}
                >
                  {row.kind}
                </span>
                <span className="mp-diff-before">{row.before}</span>
                <span className="mp-diff-after">{row.after}</span>
              </div>
            ))}
          </div>

          <div className="mp-zkir-strip">
            <div className="mp-zkir-card">
              <span className="mp-zkir-k">Halo2 k</span>
              <span className="mp-zkir-v">13</span>
              <span className="mp-zkir-sub">5,812 / 8,192 rows</span>
            </div>
            <div className="mp-zkir-card">
              <span className="mp-zkir-k">ZKIR Ops</span>
              <span className="mp-zkir-v">1,428</span>
              <span className="mp-zkir-sub">v3.2 verified</span>
            </div>
            <div className="mp-zkir-card">
              <span className="mp-zkir-k">Sim Time</span>
              <span className="mp-zkir-v">1.4ms</span>
              <span className="mp-zkir-sub">MoonVM bytecode</span>
            </div>
          </div>
        </div>

        <div className="mp-telemetry-footer">
          <span>SimWorld · txWithDiff()</span>
          <span>diffSince(snap) · inspectAllLedgers()</span>
        </div>
      </div>
    );
  }

  if (id === 'profiler') {
    return (
      <div className="mp-telemetry-panel">
        <div className="mp-telemetry-bar">
          <span className="mp-telemetry-title">5D Circuit &amp; DUST Profiler</span>
          <span className="mp-telemetry-pill is-warn">
            1 k-cliff warning (&gt;= 85%)
          </span>
        </div>

        <div className="mp-telemetry-body">
          <div className="mp-prof-table">
            <div className="mp-prof-row mp-diff-head">
              <span>Circuit</span>
              <span>k</span>
              <span>Row Fill</span>
              <span>DUST</span>
              <span>Gate</span>
            </div>
            {PROFILER_ROWS.map((row) => (
              <div key={row.circuit} className="mp-prof-row">
                <span className="mp-diff-field">{row.circuit}</span>
                <span>k={row.k}</span>
                <div className="mp-prof-bar-wrap">
                  <span>{row.rows}</span>
                  <div className="mp-prof-track">
                    <div
                      className={`mp-prof-fill${row.status === 'warn' ? ' is-warn' : ''}`}
                      style={{ width: `${row.pct}%` }}
                    />
                  </div>
                </div>
                <span>{row.dust}</span>
                <span
                  className={
                    row.status === 'warn' ? 'mp-badge-warn' : 'mp-badge-ok'
                  }
                >
                  {row.status === 'warn' ? `${row.pct}% cliff` : `${row.pct}% ok`}
                </span>
              </div>
            ))}
          </div>

          <div className="mp-zkir-strip">
            <div className="mp-zkir-card">
              <span className="mp-zkir-k">ECDSA Opt</span>
              <span className="mp-zkir-v">-1 bit k</span>
              <span className="mp-zkir-sub">Halves proving time</span>
            </div>
            <div className="mp-zkir-card">
              <span className="mp-zkir-k">5D Budget</span>
              <span className="mp-zkir-v">PASS</span>
              <span className="mp-zkir-sub">Ledger 9 limits</span>
            </div>
            <div className="mp-zkir-card">
              <span className="mp-zkir-k">Baseline</span>
              <span className="mp-zkir-v">Locked</span>
              <span className="mp-zkir-sub">.moonproof-profile</span>
            </div>
          </div>
        </div>

        <div className="mp-telemetry-footer">
          <span>moonproof profile --check</span>
          <span>profilerTable() · profilerJson()</span>
        </div>
      </div>
    );
  }

  if (id === 'audit') {
    return (
      <div className="mp-telemetry-panel">
        <div className="mp-telemetry-bar">
          <span className="mp-telemetry-title">Static MoonIr Privacy Audit</span>
          <span className="mp-telemetry-pill is-danger">
            1 High Finding · SARIF 2.1.0
          </span>
        </div>

        <div className="mp-telemetry-body">
          <div className="mp-audit-chips">
            {AUDIT_RULES.map((rule) => (
              <div
                key={rule.id}
                className={`mp-audit-chip${rule.hit ? ' is-hit' : ' is-clean'}`}
              >
                <span className="mp-audit-id">{rule.id}</span>
                <span className="mp-audit-status">{rule.status}</span>
              </div>
            ))}
          </div>

          <div className="mp-finding-box">
            <div className="mp-finding-top">
              <span className="mp-finding-rule">
                MP001 · direct-witness-disclosure
              </span>
              <span className="mp-finding-sev">High</span>
            </div>
            <p className="mp-finding-text">
              Witness <code>wit_secret_key</code> flows directly into public
              ledger sink <code>exposedKey (Cell.write)</code> in circuit{' '}
              <code>reveal</code> without a one-way cryptographic sanitizer.
            </p>
            <div className="mp-finding-remedy">
              Remediation: hash or commit via <code>persistentHash</code> or{' '}
              <code>persistentCommit</code> with witness randomness before
              writing to public ledger state.
            </div>
          </div>
        </div>

        <div className="mp-telemetry-footer">
          <span>moonproof audit · MoonIr fixed-point taint</span>
          <span>5 built-in rules (MP001–MP005)</span>
        </div>
      </div>
    );
  }

  return (
    <div className="mp-telemetry-panel">
      <div className="mp-telemetry-bar">
        <span className="mp-telemetry-title">Shrunk Invariant Counterexample</span>
        <span className="mp-telemetry-pill is-danger">
          16 steps <span aria-hidden="true">→</span> 3 minimal steps
        </span>
      </div>

      <div className="mp-telemetry-body">
        <div className="mp-shrink-compare">
          <span className="mp-shrink-stat">
            Invariant: <strong>cap_not_exceeded</strong>
          </span>
          <span className="mp-shrink-stat">
            Seed: <strong>0xDEAD_BEEF</strong>
          </span>
        </div>

        <div className="mp-seq-list">
          {SHRUNK_SEQUENCE.map((item) => (
            <div
              key={item.step}
              className={`mp-seq-step${item.bad ? ' is-violation' : ''}`}
            >
              <span className="mp-seq-idx">{item.step}</span>
              <span className="mp-seq-call">{item.call}</span>
              <span className="mp-seq-delta">{item.delta}</span>
            </div>
          ))}
        </div>

        <div className="mp-finding-remedy">
          Delta-debugging removed 13 unrelated calls (noop, reverted withdraws)
          and replayed the minimal 3-step failure with exact field diffs.
        </div>
      </div>

      <div className="mp-telemetry-footer">
        <span>InvariantDriver · deterministic replay</span>
        <span>Chain restored to initial snapshot</span>
      </div>
    </div>
  );
}

export function InspectorShowcaseSection() {
  const [activeId, setActiveId] = useState<InspectorTab['id']>(
    INSPECTOR_TABS[0]!.id,
  );
  const { copied, copy, reset } = useCopyToClipboard();

  const activeTab =
    INSPECTOR_TABS.find((t) => t.id === activeId) ?? INSPECTOR_TABS[0]!;

  const selectTab = (id: InspectorTab['id']) => {
    setActiveId(id);
    reset();
  };

  const tabElId = (id: InspectorTab['id']) => `mp-insp-tab-${id}`;
  const panelId = 'mp-insp-panel';

  return (
    <section className="mp-section" id="inspector">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">Live Inspection &amp; Telemetry</span>
          <h2 className="mp-section-title">
            See every state delta, k-cliff, leak, and minimal counterexample.
          </h2>
          <p className="mp-section-desc">
            Inspect contract execution without printf debugging. Moonproof
            exposes structured state diffs, 5D circuit budgets, static taint
            reports, and shrunk invariant traces from both CLI and SDKs.
          </p>
        </div>

        <div
          className="mp-insp-tabs"
          role="tablist"
          aria-label="Inspector telemetry modes"
        >
          {INSPECTOR_TABS.map((tab) => {
            const isActive = tab.id === activeTab.id;
            return (
              <button
                key={tab.id}
                id={tabElId(tab.id)}
                type="button"
                role="tab"
                aria-selected={isActive}
                aria-controls={panelId}
                tabIndex={isActive ? 0 : -1}
                className={`mp-insp-tab${isActive ? ' is-active' : ''}`}
                onClick={() => selectTab(tab.id)}
                onKeyDown={(e) =>
                  handleTabListKeyDown(
                    e,
                    INSPECTOR_TAB_IDS,
                    activeTab.id,
                    selectTab,
                    tabElId,
                  )
                }
              >
                <span className="mp-insp-tab-label">{tab.label}</span>
                <span className="mp-insp-tab-badge">{tab.badge}</span>
              </button>
            );
          })}
        </div>

        <div
          id={panelId}
          className="mp-insp-split"
          role="tabpanel"
          aria-labelledby={tabElId(activeTab.id)}
        >
          <div className="mp-terminal">
            <div className="mp-terminal-bar">
              <div className="mp-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>
              <span className="mp-terminal-file">{activeTab.filename}</span>
              <button
                type="button"
                className={`mp-copy-btn mp-copy-btn-dark${copied ? ' is-copied' : ''}`}
                onClick={() => void copy(activeTab.code)}
                aria-label="Copy inspector API snippet"
              >
                {copied ? 'Copied' : 'Copy'}
              </button>
            </div>
            <div className="mp-terminal-subbar">
              <span className="mp-terminal-file">{activeTab.badge}</span>
              <span className="mp-terminal-lang">{activeTab.language}</span>
            </div>
            <div className="mp-terminal-body mp-terminal-body-compact">
              <CodeView code={activeTab.code} language={activeTab.language} />
            </div>
          </div>

          <InspectorTelemetry id={activeTab.id} />
        </div>

        <div className="mp-arch-footer">
          <Link href="/guides/foundry-simulator" className="mp-inline-link">
            Foundry Simulator &amp; Invariants
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/guides/privacy-auditing" className="mp-inline-link">
            MP001–MP005 Privacy Rules
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/guides/profiling" className="mp-inline-link">
            5D Circuit &amp; DUST Profiling
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
