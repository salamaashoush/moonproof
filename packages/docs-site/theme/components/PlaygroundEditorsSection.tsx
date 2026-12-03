import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import {
  EDITOR_TARGETS,
  PLAYGROUND_SHOWCASE_VIEWS,
  type PlaygroundShowcaseView,
} from '../data/landingData';
import { handleTabListKeyDown } from './useTabListKeys';

const VIEW_IDS = PLAYGROUND_SHOWCASE_VIEWS.map((v) => v.id);

export function PlaygroundEditorsSection() {
  const [activeViewId, setActiveViewId] =
    useState<PlaygroundShowcaseView['id']>('ide');

  const activeView =
    PLAYGROUND_SHOWCASE_VIEWS.find((v) => v.id === activeViewId) ??
    PLAYGROUND_SHOWCASE_VIEWS[0]!;

  const tabElId = (id: PlaygroundShowcaseView['id']) => `mp-pg-view-tab-${id}`;
  const panelId = 'mp-pg-view-panel';

  return (
    <section className="mp-section" id="playground-and-editors">
      <div className="mp-container">
        <div className="mp-pg-header-row">
          <div className="mp-section-header mp-pg-header-copy">
            <span className="mp-eyebrow">Browser IDE &amp; Native Editors</span>
            <h2 className="mp-section-title">
              Zero-install Web Playground
              <br />
              and native editor tooling.
            </h2>
            <p className="mp-section-desc">
              Simulate, preview React dApps, and audit MP001–MP005 privacy rules
              in-browser—or code locally with <code>moonproof lsp</code>.
            </p>
          </div>

          <div
            className="mp-pg-switcher"
            role="tablist"
            aria-label="Web Playground screenshot views"
          >
            {PLAYGROUND_SHOWCASE_VIEWS.map((view) => {
              const isActive = view.id === activeView.id;
              return (
                <button
                  key={view.id}
                  id={tabElId(view.id)}
                  type="button"
                  role="tab"
                  aria-selected={isActive}
                  aria-controls={panelId}
                  tabIndex={isActive ? 0 : -1}
                  className={`mp-pg-switch-pill${isActive ? ' is-active' : ''}`}
                  onClick={() => setActiveViewId(view.id)}
                  onKeyDown={(e) =>
                    handleTabListKeyDown(
                      e,
                      VIEW_IDS,
                      activeView.id,
                      setActiveViewId,
                      tabElId,
                    )
                  }
                >
                  {view.label}
                </button>
              );
            })}
          </div>
        </div>

        <figure
          id={panelId}
          role="tabpanel"
          aria-labelledby={tabElId(activeView.id)}
          className="mp-pg-showcase"
        >
          <div className="mp-showcase-bar">
            <div className="mp-terminal-dots" aria-hidden="true">
              <span />
              <span />
              <span />
            </div>
            <span className="mp-showcase-url">{activeView.windowTitle}</span>
            <span className="mp-showcase-pill">{activeView.statusBadge}</span>
          </div>

          <div className="mp-pg-showcase-media">
            <img
              src={withBase(activeView.image)}
              alt={activeView.alt}
              className="mp-showcase-img mp-pg-screenshot"
              loading="lazy"
            />
          </div>

          <figcaption className="mp-pg-showcase-caption">
            <span>{activeView.caption}</span>
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: '18px', flexShrink: 0 }}>
              <a
                href={withBase('/playground/')}
                target="_blank"
                rel="noopener noreferrer"
                className="mp-mcp-link"
              >
                Launch Playground <span aria-hidden="true">↗</span>
              </a>
              <Link href="/guides/playground" className="mp-mcp-link">
                Web Playground Guide <span aria-hidden="true">→</span>
              </Link>
            </div>
          </figcaption>
        </figure>

        <div className="mp-pg-editors-strip">
          {EDITOR_TARGETS.map((editor) => (
            <div key={editor.id} className="mp-editor-card">
              <div className="mp-editor-card-top">
                <h3 className="mp-editor-title">{editor.name}</h3>
                <span className="mp-cap-badge">{editor.badge}</span>
              </div>
              <p className="mp-editor-desc">{editor.description}</p>
              <Link href={editor.href} className="mp-inline-link mp-editor-link">
                {editor.linkLabel}
                <span aria-hidden="true">→</span>
              </Link>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}
