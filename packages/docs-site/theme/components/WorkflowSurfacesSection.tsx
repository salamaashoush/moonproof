import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { WORKFLOW_SURFACES } from '../data/landingData';
import { CodeView } from './CodeView';
import { handleTabListKeyDown } from './useTabListKeys';

const SURFACE_IDS = WORKFLOW_SURFACES.map((item) => item.id);

export function WorkflowSurfacesSection() {
  const [activeId, setActiveId] = useState(WORKFLOW_SURFACES[0]!.id);
  const [activeCodeTabId, setActiveCodeTabId] = useState<string | null>(
    WORKFLOW_SURFACES[0]!.codeTabs?.[0]?.id ?? null,
  );

  const activeSurface =
    WORKFLOW_SURFACES.find((item) => item.id === activeId) ??
    WORKFLOW_SURFACES[0]!;

  const codeTabs = activeSurface.codeTabs;
  const codeTabIds = codeTabs ? codeTabs.map((t) => t.id) : [];
  const activeCodeTab = codeTabs
    ? (codeTabs.find((tab) => tab.id === activeCodeTabId) ?? codeTabs[0]!)
    : null;

  const displayedFilename = activeCodeTab?.filename ?? activeSurface.filename;
  const displayedLanguage = activeCodeTab?.language ?? activeSurface.language;
  const displayedCode = activeCodeTab?.code ?? activeSurface.code;
  const displayedCli = activeCodeTab?.cliCommand ?? activeSurface.cliCommand;

  const surfaceTabElId = (id: string) => `mp-surface-tab-${id}`;
  const surfacePanelId = 'mp-surface-panel';
  const codeTabElId = (id: string) => `mp-surface-code-tab-${id}`;
  const codePanelId = 'mp-surface-code-panel';

  const selectSurface = (id: string) => {
    const next = WORKFLOW_SURFACES.find((item) => item.id === id);
    setActiveId(id);
    setActiveCodeTabId(next?.codeTabs?.[0]?.id ?? null);
  };

  return (
    <section className="mp-section" id="workflows">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">Five Platform Pillars</span>
          <h2 className="mp-section-title">
            Every layer of Midnight, natively integrated.
          </h2>
          <p className="mp-section-desc">
            One Rust core powers wallets, browser playgrounds,{' '}
            <code>MoonVM</code>, <code>ZKIR v3.2</code> proving, auditing, and
            devnets.
          </p>
        </div>

        <div
          className="mp-surface-selectors"
          role="tablist"
          aria-label="Moonproof platform pillars"
        >
          {WORKFLOW_SURFACES.map((item) => {
            const isActive = item.id === activeSurface.id;
            return (
              <button
                key={item.id}
                id={surfaceTabElId(item.id)}
                type="button"
                role="tab"
                aria-selected={isActive}
                aria-controls={surfacePanelId}
                tabIndex={isActive ? 0 : -1}
                className={`mp-surface-card${isActive ? ' is-active' : ''}`}
                onClick={() => selectSurface(item.id)}
                onKeyDown={(e) =>
                  handleTabListKeyDown(
                    e,
                    SURFACE_IDS,
                    activeSurface.id,
                    selectSurface,
                    surfaceTabElId,
                  )
                }
              >
                <span className="mp-surface-eyebrow">{item.eyebrow}</span>
                <span className="mp-surface-title">{item.title}</span>
                <span className="mp-surface-tagline">{item.tagline}</span>
              </button>
            );
          })}
        </div>

        <div
          id={surfacePanelId}
          className="mp-surface-drawer"
          role="tabpanel"
          aria-labelledby={surfaceTabElId(activeSurface.id)}
        >
          <div className="mp-surface-info">
            <div>
              <span className="mp-eyebrow">{activeSurface.eyebrow}</span>
              <h3 className="mp-surface-drawer-title">
                {activeSurface.drawerTitle ?? activeSurface.title}
              </h3>
              <p className="mp-surface-drawer-desc">
                {activeSurface.description}
              </p>
            </div>

            <div className="mp-highlight-grid">
              {activeSurface.highlights.map((item) => (
                <div key={item.title} className="mp-highlight-card">
                  <div className="mp-highlight-head">
                    <span className="mp-highlight-dot" aria-hidden="true" />
                    <span className="mp-highlight-title">{item.title}</span>
                  </div>
                  <p className="mp-highlight-detail">{item.detail}</p>
                </div>
              ))}
            </div>

            <div className="mp-surface-cli">
              <span className="mp-terminal-prompt" aria-hidden="true">
                $
              </span>
              <code>{displayedCli}</code>
            </div>

            <div className="mp-surface-links">
              {activeSurface.links.map((link) => (
                <Link
                  key={link.href}
                  href={link.href}
                  className="mp-inline-link"
                >
                  {link.label}
                  <span aria-hidden="true">→</span>
                </Link>
              ))}
            </div>
          </div>

          <div className="mp-surface-code">
            {codeTabs && activeCodeTab ? (
              <>
                <div className="mp-code-chrome mp-code-chrome-tabs">
                  <div
                    className="mp-code-tabs"
                    role="tablist"
                    aria-label={`${activeSurface.title} languages`}
                  >
                    {codeTabs.map((tab) => {
                      const isTabActive = tab.id === activeCodeTab.id;
                      return (
                        <button
                          key={tab.id}
                          id={codeTabElId(tab.id)}
                          type="button"
                          role="tab"
                          aria-selected={isTabActive}
                          aria-controls={codePanelId}
                          tabIndex={isTabActive ? 0 : -1}
                          className={`mp-code-tab${isTabActive ? ' is-active' : ''}`}
                          onClick={() => setActiveCodeTabId(tab.id)}
                          onKeyDown={(e) =>
                            handleTabListKeyDown(
                              e,
                              codeTabIds,
                              activeCodeTab.id,
                              setActiveCodeTabId,
                              codeTabElId,
                            )
                          }
                        >
                          {tab.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
                <div
                  id={codePanelId}
                  className="mp-tabpanel-flex"
                  role="tabpanel"
                  aria-labelledby={codeTabElId(activeCodeTab.id)}
                >
                  <div className="mp-terminal-subbar">
                    <span className="mp-terminal-file">{displayedFilename}</span>
                    <span className="mp-terminal-lang">{displayedLanguage}</span>
                  </div>
                  <div className="mp-code-scroll">
                    <CodeView code={displayedCode} language={displayedLanguage} />
                  </div>
                </div>
              </>
            ) : (
              <>
                <div className="mp-code-chrome">
                  <span className="mp-terminal-file">{displayedFilename}</span>
                  <span className="mp-terminal-lang">{displayedLanguage}</span>
                </div>
                <div className="mp-code-scroll">
                  <CodeView code={displayedCode} language={displayedLanguage} />
                </div>
              </>
            )}
          </div>
        </div>
      </div>
    </section>
  );
}
