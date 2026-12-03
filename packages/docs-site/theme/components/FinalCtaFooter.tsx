import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';

export function FinalCtaFooter() {
  const logoSrc = withBase('/logo.svg');
  const llmsUrl = withBase('/llms.txt');

  return (
    <div className="mp-closing">
      <section className="mp-cta-section" aria-label="Get started">
        <div className="mp-container">
          <div className="mp-cta-box">
            <div className="mp-cta-copy">
              <span className="mp-eyebrow">Ready to Build on Midnight</span>
              <h2 className="mp-cta-title">
                One binary. Nine languages. Zero Docker required for tests.
              </h2>
              <p className="mp-cta-desc">
                Install <code>moonproof</code> and run your first Foundry
                invariant test, <code>MP001</code>–<code>MP005</code> privacy
                audit, and Halo2 profile check in under 60 seconds.
              </p>
            </div>
            <div className="mp-cta-actions">
              <Link
                href="/getting-started/quickstart"
                className="mp-btn mp-btn-primary"
              >
                Get started in 60s
                <span aria-hidden="true">→</span>
              </Link>
              <Link href="/reference/cli" className="mp-btn mp-btn-secondary">
                Explore 32 CLI commands
              </Link>
            </div>
          </div>
        </div>
      </section>

      <footer className="mp-footer">
        <div className="mp-container mp-footer-inner">
          <div className="mp-footer-brand">
            <div className="mp-footer-logo-row">
              <img
                src={logoSrc}
                alt="Moonproof"
                width={26}
                height={26}
              />
              <span className="mp-footer-name">Moonproof</span>
            </div>
            <p className="mp-footer-copy">
              MIT / Apache-2.0 · Independent community developer framework for
              Midnight
            </p>
          </div>

          <nav className="mp-footer-links" aria-label="Footer navigation">
            <Link href="/getting-started/overview" className="mp-footer-link">
              Docs
            </Link>
            <Link href="/guides/foundry-simulator" className="mp-footer-link">
              Foundry
            </Link>
            <Link href="/sdks/overview" className="mp-footer-link">
              SDKs
            </Link>
            <Link href="/reference/cli" className="mp-footer-link">
              CLI
            </Link>
            <Link href="/reference/architecture" className="mp-footer-link">
              Architecture
            </Link>
            <a
              href={llmsUrl}
              target="_blank"
              rel="noreferrer"
              className="mp-footer-link"
            >
              llms.txt
            </a>
            <a
              href="https://github.com/salamaashoush/moonproof"
              target="_blank"
              rel="noreferrer"
              className="mp-footer-link"
            >
              GitHub
            </a>
          </nav>
        </div>
      </footer>
    </div>
  );
}
