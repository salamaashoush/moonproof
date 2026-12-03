import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { HERO_CODE_TABS, INSTALL_METHODS } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const INSTALL_IDS = INSTALL_METHODS.map((m) => m.id);
const HERO_TAB_IDS = HERO_CODE_TABS.map((t) => t.id);

export function HeroSection() {
  const [installId, setInstallId] = useState(INSTALL_METHODS[0]!.id);
  const installCopy = useCopyToClipboard();

  const [codeTabId, setCodeTabId] = useState(HERO_CODE_TABS[0]!.id);
  const codeCopy = useCopyToClipboard();

  const activeInstall =
    INSTALL_METHODS.find((m) => m.id === installId) ?? INSTALL_METHODS[0]!;
  const activeTab =
    HERO_CODE_TABS.find((t) => t.id === codeTabId) ?? HERO_CODE_TABS[0]!;

  const selectInstall = (id: string) => {
    setInstallId(id);
    installCopy.reset();
  };

  const selectCodeTab = (id: string) => {
    setCodeTabId(id);
    codeCopy.reset();
  };

  const installTabElId = (id: string) => `mp-install-tab-${id}`;
  const installPanelId = 'mp-install-panel';
  const heroTabElId = (id: string) => `mp-hero-tab-${id}`;
  const heroPanelId = 'mp-hero-panel';

  return (
    <section className="mp-hero" aria-label="Introduction">
      <div className="mp-hero-backdrop" aria-hidden="true">
        <div className="mp-hero-glow" />
        <div className="mp-hero-grid" />
      </div>

      <div className="mp-container mp-hero-inner">
        <div className="mp-hero-copy">
          <Link href="/reference/architecture" className="mp-status-pill">
            <span className="mp-status-dot" aria-hidden="true" />
            <span>Ledger 8 &amp; 9 · CLI · Wallets · Playground · 9 SDKs</span>
            <span className="mp-status-arrow" aria-hidden="true">
              →
            </span>
          </Link>

          <h1 className="mp-hero-title">
            The native platform
            <br />
            <span className="mp-hero-title-accent">for Midnight.</span>
          </h1>

          <p className="mp-hero-lead">
            One Rust platform for Midnight: universal wallets, Web Playground
            IDE, MoonVM &amp; Halo2 proving, privacy auditing, and 9-language
            SDKs.
          </p>

          <div className="mp-hero-actions">
            <Link href="/getting-started/quickstart" className="mp-btn mp-btn-primary">
              Get started in 60s
              <span aria-hidden="true">→</span>
            </Link>
            <a
              href={withBase('/playground/')}
              target="_blank"
              rel="noopener noreferrer"
              className="mp-btn mp-btn-secondary"
            >
              Try Playground
              <span aria-hidden="true">↗</span>
            </a>
            <a
              href="https://github.com/salamaashoush/moonproof"
              target="_blank"
              rel="noreferrer"
              className="mp-btn mp-btn-ghost"
            >
              GitHub
              <span aria-hidden="true">↗</span>
            </a>
          </div>

          <div className="mp-install-box">
            <div className="mp-install-header">
              <div
                className="mp-install-tabs"
                role="tablist"
                aria-label="Install method"
              >
                {INSTALL_METHODS.map((method) => {
                  const isActive = method.id === activeInstall.id;
                  return (
                    <button
                      key={method.id}
                      id={installTabElId(method.id)}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      aria-controls={installPanelId}
                      tabIndex={isActive ? 0 : -1}
                      className={`mp-install-tab${isActive ? ' is-active' : ''}`}
                      onClick={() => selectInstall(method.id)}
                      onKeyDown={(e) =>
                        handleTabListKeyDown(
                          e,
                          INSTALL_IDS,
                          activeInstall.id,
                          selectInstall,
                          installTabElId,
                        )
                      }
                    >
                      {method.label}
                    </button>
                  );
                })}
              </div>
              <button
                type="button"
                className={`mp-copy-btn${installCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void installCopy.copy(activeInstall.command)}
                aria-label="Copy install command"
              >
                {installCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>
            <div
              id={installPanelId}
              role="tabpanel"
              aria-labelledby={installTabElId(activeInstall.id)}
            >
              <div className="mp-install-cmd-row">
                <span className="mp-install-prompt" aria-hidden="true">
                  $
                </span>
                <code className="mp-install-cmd">{activeInstall.command}</code>
              </div>
              <div className="mp-install-note">{activeInstall.note}</div>
            </div>
          </div>
        </div>

        <div>
          <div className="mp-terminal">
            <div className="mp-terminal-bar">
              <div className="mp-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>

              <div
                className="mp-terminal-tabs"
                role="tablist"
                aria-label="Workflow examples"
              >
                {HERO_CODE_TABS.map((tab) => {
                  const isActive = tab.id === activeTab.id;
                  return (
                    <button
                      key={tab.id}
                      id={heroTabElId(tab.id)}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      aria-controls={heroPanelId}
                      tabIndex={isActive ? 0 : -1}
                      className={`mp-terminal-tab${isActive ? ' is-active' : ''}`}
                      onClick={() => selectCodeTab(tab.id)}
                      onKeyDown={(e) =>
                        handleTabListKeyDown(
                          e,
                          HERO_TAB_IDS,
                          activeTab.id,
                          selectCodeTab,
                          heroTabElId,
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
                className={`mp-copy-btn mp-copy-btn-dark${codeCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void codeCopy.copy(activeTab.code)}
                aria-label="Copy code snippet"
              >
                {codeCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>

            <div
              id={heroPanelId}
              className="mp-tabpanel-flex"
              role="tabpanel"
              aria-labelledby={heroTabElId(activeTab.id)}
            >
              <div className="mp-terminal-subbar">
                <span className="mp-terminal-file">{activeTab.filename}</span>
                <span className="mp-terminal-lang">{activeTab.language}</span>
              </div>

              <div className="mp-terminal-body">
                <CodeView code={activeTab.code} language={activeTab.language} />
              </div>

              <div className="mp-terminal-footer">
                <div className="mp-terminal-runline">
                  <span className="mp-terminal-prompt" aria-hidden="true">
                    $
                  </span>
                  <span>{activeTab.terminalCmd}</span>
                </div>
                {activeTab.terminalLines.map((line) => (
                  <div
                    key={line.text}
                    className={`mp-terminal-out-${line.tone ?? 'muted'}`}
                  >
                    {line.text}
                  </div>
                ))}
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
