import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { POLYGLOT_LANGUAGES } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const LANG_IDS = POLYGLOT_LANGUAGES.map((lang) => lang.id);

export function PolyglotTestingSection() {
  const [activeId, setActiveId] = useState(POLYGLOT_LANGUAGES[0]!.id);
  const { copied, copy, reset } = useCopyToClipboard();

  const activeLang =
    POLYGLOT_LANGUAGES.find((lang) => lang.id === activeId) ??
    POLYGLOT_LANGUAGES[0]!;

  const selectLang = (id: string) => {
    setActiveId(id);
    reset();
  };

  const tabElId = (id: string) => `mp-polyglot-tab-${id}`;
  const panelId = 'mp-polyglot-panel';

  return (
    <section className="mp-section mp-section-alt" id="polyglot-testing">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">9-Language Declarative Testing</span>
          <h2 className="mp-section-title">
            One Rust simulator core. Idiomatic testing DSLs in 9 languages.
          </h2>
          <p className="mp-section-desc">
            Every host SDK shares the exact same <code>SimWorld</code>, scoped
            witness stack, and <code>InvariantDriver</code> shrinking engine.
            Switch languages below to compare the same scoped-witness invariant
            campaign in native syntax.
          </p>
        </div>

        <div
          className="mp-lang-switcher"
          role="tablist"
          aria-label="Select SDK language"
        >
          {POLYGLOT_LANGUAGES.map((lang) => {
            const isActive = lang.id === activeLang.id;
            return (
              <button
                key={lang.id}
                id={tabElId(lang.id)}
                type="button"
                role="tab"
                aria-selected={isActive}
                aria-controls={panelId}
                tabIndex={isActive ? 0 : -1}
                className={`mp-lang-tab${isActive ? ' is-active' : ''}`}
                onClick={() => selectLang(lang.id)}
                onKeyDown={(e) =>
                  handleTabListKeyDown(
                    e,
                    LANG_IDS,
                    activeLang.id,
                    selectLang,
                    tabElId,
                  )
                }
              >
                <span>{lang.name}</span>
                <span className="mp-lang-tab-tag">{lang.shortTag}</span>
              </button>
            );
          })}
        </div>

        <div
          id={panelId}
          className="mp-polyglot-shell"
          role="tabpanel"
          aria-labelledby={tabElId(activeLang.id)}
        >
          <div className="mp-terminal">
            <div className="mp-terminal-bar">
              <div className="mp-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>
              <span className="mp-terminal-file">{activeLang.filename}</span>
              <button
                type="button"
                className={`mp-copy-btn mp-copy-btn-dark${copied ? ' is-copied' : ''}`}
                onClick={() => void copy(activeLang.code)}
                aria-label={`Copy ${activeLang.name} testing snippet`}
              >
                {copied ? 'Copied' : 'Copy'}
              </button>
            </div>

            <div className="mp-terminal-subbar">
              <span className="mp-terminal-file">{activeLang.binding}</span>
              <span className="mp-terminal-lang">{activeLang.language}</span>
            </div>

            <div className="mp-terminal-body">
              <CodeView code={activeLang.code} language={activeLang.language} />
            </div>
          </div>

          <aside className="mp-polyglot-meta">
            <div className="mp-polyglot-head">
              <h3 className="mp-polyglot-name">{activeLang.name}</h3>
              <span className="mp-polyglot-pill">{activeLang.shortTag}</span>
            </div>

            <p className="mp-polyglot-idiom">{activeLang.dslFeature}</p>

            <div className="mp-polyglot-facts">
              <div className="mp-polyglot-fact">
                <span className="mp-polyglot-fact-label">Package / Crate</span>
                <code className="mp-polyglot-fact-val">
                  {activeLang.binding}
                </code>
              </div>
              <div className="mp-polyglot-fact">
                <span className="mp-polyglot-fact-label">Install</span>
                <code className="mp-polyglot-fact-val">
                  {activeLang.installCmd}
                </code>
              </div>
            </div>

            <div className="mp-polyglot-actions">
              <Link href={activeLang.docHref} className="mp-btn mp-btn-primary">
                Read {activeLang.name} SDK Guide
                <span aria-hidden="true">→</span>
              </Link>
              <Link href="/sdks/overview" className="mp-inline-link">
                Compare all 9 SDK targets
                <span aria-hidden="true">→</span>
              </Link>
            </div>
          </aside>
        </div>
      </div>
    </section>
  );
}
