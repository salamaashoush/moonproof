import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { WHY_MOONPROOF_POINTS } from '../data/landingData';
import { handleTabListKeyDown } from './useTabListKeys';

type BenchMode = 'agentic' | 'moonvm';
const BENCH_MODES: readonly BenchMode[] = ['agentic', 'moonvm'];

export function BenchmarksSection() {
  const [mode, setMode] = useState<BenchMode>('agentic');

  const tabElId = (id: BenchMode) => `mp-bench-tab-${id}`;
  const panelId = 'mp-bench-panel';

  return (
    <section className="mp-section mp-section-alt" id="benchmarks">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">Measured Engineering Results</span>
          <h2 className="mp-section-title">
            Verified speedups on MoonVM and 9/9 agentic eval pass rates.
          </h2>
          <p className="mp-section-desc">
            Every number below is measured directly against the Moonproof
            codebase: MoonVM register bytecode benchmarks, direct ZKIR v3.2
            optimization, and the 9-task Compact agent evaluation suite.
          </p>
        </div>

        <div className="mp-bench-grid">
          <div className="mp-bench-card">
            <div className="mp-bench-switch">
              <div
                className="mp-bench-tabs"
                role="tablist"
                aria-label="Benchmark category"
              >
                <button
                  id={tabElId('agentic')}
                  type="button"
                  role="tab"
                  aria-selected={mode === 'agentic'}
                  aria-controls={panelId}
                  tabIndex={mode === 'agentic' ? 0 : -1}
                  className={`mp-bench-tab${mode === 'agentic' ? ' is-active' : ''}`}
                  onClick={() => setMode('agentic')}
                  onKeyDown={(e) =>
                    handleTabListKeyDown(e, BENCH_MODES, mode, setMode, tabElId)
                  }
                >
                  Agentic Eval (9 tasks)
                </button>
                <button
                  id={tabElId('moonvm')}
                  type="button"
                  role="tab"
                  aria-selected={mode === 'moonvm'}
                  aria-controls={panelId}
                  tabIndex={mode === 'moonvm' ? 0 : -1}
                  className={`mp-bench-tab${mode === 'moonvm' ? ' is-active' : ''}`}
                  onClick={() => setMode('moonvm')}
                  onKeyDown={(e) =>
                    handleTabListKeyDown(e, BENCH_MODES, mode, setMode, tabElId)
                  }
                >
                  MoonVM &amp; ZKIR v3.2
                </button>
              </div>
              <span className="mp-bench-tag">
                {mode === 'agentic'
                  ? 'Baseline vs MCP + Skills'
                  : 'AST Interpreter vs MoonVM'}
              </span>
            </div>

            <div
              id={panelId}
              role="tabpanel"
              aria-labelledby={tabElId(mode)}
              className="mp-bench-panel"
            >
              {mode === 'agentic' ? (
                <>
                  <div className="mp-metric-rows">
                    <div className="mp-metric-row">
                      <div className="mp-metric-top">
                        <span className="mp-metric-label">
                          First-shot secure pass (secure_pass@1)
                        </span>
                        <span className="mp-metric-delta">
                          <span className="mp-metric-old">55.6% (5/9)</span>{' '}
                          <span aria-hidden="true">→</span>{' '}
                          <span className="mp-metric-new">100.0% (9/9)</span>
                        </span>
                      </div>
                      <div className="mp-bar-stack">
                        <div className="mp-bar-track">
                          <div
                            className="mp-bar-base"
                            style={{ width: '55.6%' }}
                          />
                        </div>
                        <div className="mp-bar-track">
                          <div className="mp-bar-win" style={{ width: '100%' }} />
                        </div>
                      </div>
                    </div>

                    <div className="mp-metric-row">
                      <div className="mp-metric-top">
                        <span className="mp-metric-label">
                          Privacy audit pass (MP001–MP005)
                        </span>
                        <span className="mp-metric-delta">
                          <span className="mp-metric-old">66.7%</span>{' '}
                          <span aria-hidden="true">→</span>{' '}
                          <span className="mp-metric-new">100.0%</span>
                        </span>
                      </div>
                      <div className="mp-bar-stack">
                        <div className="mp-bar-track">
                          <div
                            className="mp-bar-base"
                            style={{ width: '66.7%' }}
                          />
                        </div>
                        <div className="mp-bar-track">
                          <div className="mp-bar-win" style={{ width: '100%' }} />
                        </div>
                      </div>
                    </div>
                  </div>

                  <div className="mp-bench-minis">
                    <div className="mp-bench-mini">
                      <div className="mp-bench-mini-val">-43%</div>
                      <div className="mp-bench-mini-label">
                        Median wall-clock time to green build
                      </div>
                    </div>
                    <div className="mp-bench-mini">
                      <div className="mp-bench-mini-val">-33%</div>
                      <div className="mp-bench-mini-label">
                        Median agent turns per Compact task
                      </div>
                    </div>
                  </div>

                  <p className="mp-bench-note">
                    Graded automatically on <code>compactc</code> compilation,
                    simulator behavior, static <code>MP001</code>–
                    <code>MP005</code> checks, and circuit budgets in{' '}
                    <code>evals/</code>.
                  </p>
                </>
              ) : (
                <>
                  <div className="mp-metric-rows">
                    <div className="mp-metric-row">
                      <div className="mp-metric-top">
                        <span className="mp-metric-label">
                          Read circuit throughput (MoonVM vs AST)
                        </span>
                        <span className="mp-metric-delta">
                          <span className="mp-metric-old">1.0×</span>{' '}
                          <span aria-hidden="true">→</span>{' '}
                          <span className="mp-metric-new">19× faster</span>
                        </span>
                      </div>
                      <div className="mp-bar-stack">
                        <div className="mp-bar-track">
                          <div className="mp-bar-base" style={{ width: '5.3%' }} />
                        </div>
                        <div className="mp-bar-track">
                          <div className="mp-bar-win" style={{ width: '100%' }} />
                        </div>
                      </div>
                    </div>

                    <div className="mp-metric-row">
                      <div className="mp-metric-top">
                        <span className="mp-metric-label">
                          Constructor execution (MoonVM vs AST)
                        </span>
                        <span className="mp-metric-delta">
                          <span className="mp-metric-old">1.0×</span>{' '}
                          <span aria-hidden="true">→</span>{' '}
                          <span className="mp-metric-new">7.6× faster</span>
                        </span>
                      </div>
                      <div className="mp-bar-stack">
                        <div className="mp-bar-track">
                          <div
                            className="mp-bar-base"
                            style={{ width: '13.2%' }}
                          />
                        </div>
                        <div className="mp-bar-track">
                          <div className="mp-bar-win" style={{ width: '100%' }} />
                        </div>
                      </div>
                    </div>
                  </div>

                  <div className="mp-bench-minis">
                    <div className="mp-bench-mini">
                      <div className="mp-bench-mini-val">-1 bit k</div>
                      <div className="mp-bench-mini-label">
                        Halo2 k reduction on ECDSA circuits (halves proving time)
                      </div>
                    </div>
                    <div className="mp-bench-mini">
                      <div className="mp-bench-mini-val">16 / 16</div>
                      <div className="mp-bench-mini-label">
                        Direct ZKIR v3.2 fixture parity &amp; 3-way conformance
                      </div>
                    </div>
                  </div>

                  <p className="mp-bench-note">
                    MoonVM compiles <code>MoonIr</code> into register bytecode
                    with bit-identical Ledger 9 state transitions across all 16
                    conformance fixtures.
                  </p>
                </>
              )}
            </div>
          </div>

          <div className="mp-why-card">
            <h3 className="mp-why-title">
              Why Midnight teams choose Moonproof
            </h3>

            <ul className="mp-why-list">
              {WHY_MOONPROOF_POINTS.map((point) => (
                <li key={point.num} className="mp-why-item">
                  <span className="mp-why-num">{point.num}</span>
                  <div>
                    <strong>{point.title}.</strong> {point.detail}
                  </div>
                </li>
              ))}
            </ul>

            <div className="mp-why-footer">
              <Link href="/reference/architecture" className="mp-inline-link">
                Read Architecture &amp; Conformance
                <span aria-hidden="true">→</span>
              </Link>
              <Link href="/getting-started/overview" className="mp-inline-link">
                Framework Overview
                <span aria-hidden="true">→</span>
              </Link>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
