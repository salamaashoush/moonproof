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
              <span className="mp-eyebrow">Ready to Ship on Midnight</span>
              <h2 className="mp-cta-title">One native platform for Midnight.</h2>
              <p className="mp-cta-desc">
                Install <code>moonproof</code> or add <code>@moonproof/react</code>{' '}
                to build, simulate, audit, prove, and connect Midnight dApps in
                under 60 seconds.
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
              <Link href="/wallet/web-and-react" className="mp-btn mp-btn-secondary">
                Wallet &amp; dApp Stack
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
              MIT / Apache-2.0 · Independent community platform for Midnight
            </p>
          </div>

          <nav className="mp-footer-links" aria-label="Footer navigation">
            <Link href="/getting-started/overview" className="mp-footer-link">
              Docs
            </Link>
            <Link href="/wallet/web-and-react" className="mp-footer-link">
              Wallets &amp; UI
            </Link>
            <Link href="/guides/playground" className="mp-footer-link">
              Playground
            </Link>
            <Link href="/guides/simulator" className="mp-footer-link">
              Simulator
            </Link>
            <Link href="/sdks/overview" className="mp-footer-link">
              SDKs
            </Link>
            <Link href="/reference/proof-server" className="mp-footer-link">
              Proof Server
            </Link>
            <Link href="/reference/architecture" className="mp-footer-link">
              Architecture
            </Link>
            <Link href="/reference/cli" className="mp-footer-link">
              CLI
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
