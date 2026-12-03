import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { MCP_SETUP_TABS } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const MCP_TAB_IDS = MCP_SETUP_TABS.map((t) => t.id);

export function AiMcpSection() {
  const [activeTabId, setActiveTabId] = useState(MCP_SETUP_TABS[0]!.id);
  const urlCopy = useCopyToClipboard();
  const setupCopy = useCopyToClipboard();

  const activeTab =
    MCP_SETUP_TABS.find((t) => t.id === activeTabId) ?? MCP_SETUP_TABS[0]!;

  const llmsTxtPath = withBase('/llms.txt');
  const llmsFullTxtPath = withBase('/llms-full.txt');

  const copyResourceUrl = (id: string, relativePath: string) => {
    const origin =
      typeof window !== 'undefined' && window.location?.origin
        ? window.location.origin
        : 'https://salamaashoush.github.io';
    void urlCopy.copy(`${origin}${relativePath}`, id);
  };

  const selectTab = (id: string) => {
    setActiveTabId(id);
    setupCopy.reset();
  };

  const tabElId = (id: string) => `mp-mcp-tab-${id}`;
  const panelId = 'mp-mcp-panel';

  return (
    <section className="mp-section mp-section-alt" id="ai-and-mcp">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">AI-Native Tooling &amp; Docs</span>
          <h2 className="mp-section-title">
            Native MCP server, Compact Agent Skills, and clean LLM docs.
          </h2>
          <p className="mp-section-desc">
            Give Claude Code, Cursor, or Zed deterministic compiler, simulator,
            privacy, and circuit-budget feedback via <code>moonproof mcp</code>{' '}
            and <code>moonproof agent init</code>. Every CLI command emits
            strict <code>--json</code> on stdout.
          </p>
        </div>

        <div className="mp-llm-split">
          <div className="mp-llm-cards">
            <div className="mp-llm-card">
              <div className="mp-llm-card-top">
                <div>
                  <div className="mp-llm-badge">AGENT SCAFFOLD</div>
                  <h3 className="mp-llm-card-title">
                    moonproof mcp &amp; moonproof agent init
                  </h3>
                </div>
                <Link href="/reference/ai-agents" className="mp-open-link">
                  Guide <span aria-hidden="true">→</span>
                </Link>
              </div>
              <p className="mp-llm-card-desc">
                Zero-Node stdio MCP server with 6 atomic tools and 4 resources (
                <code>compact_check</code>, <code>compact_test</code>,{' '}
                <code>compact_inspect</code>, <code>compact_profile</code>,{' '}
                <code>compact_docs</code>, <code>compact_fmt_fixup</code>)
                plus scaffolded <code>AGENTS.md</code> and Compact Skills.
              </p>
            </div>

            <div className="mp-llm-card">
              <div className="mp-llm-card-top">
                <div>
                  <div className="mp-llm-badge">INDEX</div>
                  <h3 className="mp-llm-card-title">/llms.txt</h3>
                </div>
                <div className="mp-llm-card-actions">
                  <button
                    type="button"
                    className={`mp-copy-btn${urlCopy.copiedKey === 'llms' ? ' is-copied' : ''}`}
                    onClick={() => copyResourceUrl('llms', llmsTxtPath)}
                    aria-label="Copy /llms.txt URL"
                  >
                    {urlCopy.copiedKey === 'llms' ? 'Copied URL' : 'Copy URL'}
                  </button>
                  <a
                    href={llmsTxtPath}
                    target="_blank"
                    rel="noreferrer"
                    className="mp-open-link"
                    aria-label="Open /llms.txt in new tab"
                  >
                    Open <span aria-hidden="true">↗</span>
                  </a>
                </div>
              </div>
              <p className="mp-llm-card-desc">
                Concise llmstxt.org index mapping every guide, SDK page, CLI
                command, and architecture reference with short summaries.
              </p>
            </div>

            <div className="mp-llm-card">
              <div className="mp-llm-card-top">
                <div>
                  <div className="mp-llm-badge">FULL CORPUS</div>
                  <h3 className="mp-llm-card-title">/llms-full.txt</h3>
                </div>
                <div className="mp-llm-card-actions">
                  <button
                    type="button"
                    className={`mp-copy-btn${urlCopy.copiedKey === 'llms-full' ? ' is-copied' : ''}`}
                    onClick={() => copyResourceUrl('llms-full', llmsFullTxtPath)}
                    aria-label="Copy /llms-full.txt URL"
                  >
                    {urlCopy.copiedKey === 'llms-full' ? 'Copied URL' : 'Copy URL'}
                  </button>
                  <a
                    href={llmsFullTxtPath}
                    target="_blank"
                    rel="noreferrer"
                    className="mp-open-link"
                    aria-label="Open /llms-full.txt in new tab"
                  >
                    Open <span aria-hidden="true">↗</span>
                  </a>
                </div>
              </div>
              <p className="mp-llm-card-desc">
                Complete Moonproof developer documentation concatenated into one
                clean Markdown file validated against the Rust source tree.
              </p>
            </div>
          </div>

          <div className="mp-terminal">
            <div className="mp-terminal-bar">
              <div
                className="mp-terminal-tabs"
                role="tablist"
                aria-label="MCP client configuration"
              >
                {MCP_SETUP_TABS.map((tab) => {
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
                      className={`mp-terminal-tab${isActive ? ' is-active' : ''}`}
                      onClick={() => selectTab(tab.id)}
                      onKeyDown={(e) =>
                        handleTabListKeyDown(
                          e,
                          MCP_TAB_IDS,
                          activeTab.id,
                          selectTab,
                          tabElId,
                        )
                      }
                    >
                      {tab.label}
                    </button>
                  );
                })}
              </div>
              <button
                type="button"
                className={`mp-copy-btn mp-copy-btn-dark${setupCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void setupCopy.copy(activeTab.code)}
                aria-label="Copy MCP config"
              >
                {setupCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>

            <div
              id={panelId}
              className="mp-tabpanel-flex"
              role="tabpanel"
              aria-labelledby={tabElId(activeTab.id)}
            >
              <div className="mp-terminal-subbar">
                <span className="mp-terminal-file">{activeTab.filename}</span>
                <span className="mp-terminal-lang">{activeTab.language}</span>
              </div>

              <div className="mp-terminal-body mp-terminal-body-mcp">
                <CodeView
                  code={activeTab.code}
                  language={activeTab.language}
                  showLineNumbers={false}
                />
              </div>

              <div className="mp-mcp-footer">
                <span>
                  Run <code>moonproof agent init</code> to generate config +
                  Compact skills
                </span>
                <Link href="/reference/ai-agents" className="mp-mcp-link">
                  AI Agents &amp; MCP Guide <span aria-hidden="true">→</span>
                </Link>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
