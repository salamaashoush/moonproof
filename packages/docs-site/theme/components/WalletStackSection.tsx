import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { WALLET_STACK_TABS } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const WALLET_TAB_IDS = WALLET_STACK_TABS.map((t) => t.id);

export function WalletStackSection() {
  const [activeTabId, setActiveTabId] = useState(WALLET_STACK_TABS[0]!.id);
  const codeCopy = useCopyToClipboard();

  const activeTab =
    WALLET_STACK_TABS.find((t) => t.id === activeTabId) ?? WALLET_STACK_TABS[0]!;

  const selectTab = (id: string) => {
    setActiveTabId(id);
    codeCopy.reset();
  };

  const tabElId = (id: string) => `mp-wallet-tab-${id}`;
  const panelId = 'mp-wallet-panel';

  return (
    <section className="mp-section mp-section-alt" id="wallet-stack">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">Universal Midnight Wallet Ecosystem</span>
          <h2 className="mp-section-title">
            One wallet stack from React Shadow DOM UI to native apps.
          </h2>
          <p className="mp-section-desc">
            Connect all 9 Midnight wallets with <code>@moonproof/wallet</code>,{' '}
            <code>@moonproof/wallet-ui</code>, and <code>@moonproof/react</code>
            ; bridge a zero-key Chrome MV3 extension to the 5-platform app; or
            run the 14-route HTTP Wallet Server on <code>:6310</code>.
          </p>
        </div>

        <div className="mp-wallet-split">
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
                aria-label="Wallet stack packages and surfaces"
              >
                {WALLET_STACK_TABS.map((tab) => {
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
                          WALLET_TAB_IDS,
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
                className={`mp-copy-btn mp-copy-btn-dark${codeCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void codeCopy.copy(activeTab.code)}
                aria-label="Copy wallet code snippet"
              >
                {codeCopy.copied ? 'Copied' : 'Copy'}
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
                <span className="mp-terminal-lang">{activeTab.badge}</span>
              </div>

              <div className="mp-wallet-summary">{activeTab.summary}</div>

              <div className="mp-terminal-body mp-terminal-body-compact">
                <CodeView code={activeTab.code} language={activeTab.language} />
              </div>

              <div className="mp-mcp-footer">
                <span>
                  BIP44 <code>m/44&apos;/2400&apos;</code> · Argon2id / AES-256-GCM
                </span>
                <Link href={activeTab.docHref} className="mp-mcp-link">
                  {activeTab.docLabel} <span aria-hidden="true">→</span>
                </Link>
              </div>
            </div>
          </div>

          <figure className="mp-wallet-showcase">
            <div className="mp-showcase-bar">
              <div className="mp-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>
              <span className="mp-showcase-title">
                @moonproof/wallet-ui · Shadow DOM
              </span>
              <span className="mp-showcase-pill">CAIP-372 v4.1</span>
            </div>

            <div className="mp-wallet-showcase-media">
              <img
                src={withBase('/images/wallet-connect-modal.png')}
                alt="Moonproof Shadow DOM Connect Wallet modal"
                className="mp-showcase-img mp-wallet-screenshot"
                loading="lazy"
              />
            </div>

            <figcaption className="mp-showcase-caption">
              9 built-in Midnight wallets · 5 theme presets · Zero-key MV3 relay
            </figcaption>
          </figure>
        </div>

        <div className="mp-arch-footer">
          <Link href="/wallet/web-and-react" className="mp-inline-link">
            Wallet SDK, Shadow DOM UI &amp; React
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/wallet/wallet-server" className="mp-inline-link">
            HTTP Wallet Server (14 routes)
            <span aria-hidden="true">→</span>
          </Link>
          <Link
            href="/wallet/desktop-mobile-and-extension"
            className="mp-inline-link"
          >
            5-Platform App &amp; Zero-Key MV3 Extension
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/guides/wallets-and-networks" className="mp-inline-link">
            CLI Keystore, Faucet &amp; Networks
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
