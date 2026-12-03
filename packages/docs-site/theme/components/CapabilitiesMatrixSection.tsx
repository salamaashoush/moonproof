import { Link } from '@rspress/core/theme';
import { CAPABILITIES_MATRIX, type CapabilityItem } from '../data/landingData';

function CapabilityIcon({ icon }: { icon: CapabilityItem['icon'] }) {
  switch (icon) {
    case 'vm':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <rect x="4" y="4" width="16" height="16" rx="3" />
          <path d="M9 9h6v6H9z" />
          <path d="M9 1v3M15 1v3M9 20v3M15 20v3M1 9h3M1 15h3M20 9h3M20 15h3" />
        </svg>
      );
    case 'zkir':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <polygon points="12 2 21 7 21 17 12 22 3 17 3 7 12 2" />
          <path d="M12 22V12M21 7l-9 5-9-5" />
        </svg>
      );
    case 'sim':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <polygon points="6 3 20 12 6 21 6 3" />
        </svg>
      );
    case 'shrink':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <polyline points="4 14 10 14 10 20" />
          <polyline points="20 10 14 10 14 4" />
          <line x1="14" y1="10" x2="21" y2="3" />
          <line x1="3" y1="21" x2="10" y2="14" />
        </svg>
      );
    case 'shield':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
          <path d="M9 12l2 2 4-4" />
        </svg>
      );
    case 'gauge':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M12 14l4-4" />
          <path d="M3.34 19a10 10 0 1 1 17.32 0" />
        </svg>
      );
    case 'pkg':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M16.5 9.4l-9-5.19" />
          <path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z" />
          <polyline points="3.27 6.96 12 12.01 20.73 6.96" />
          <line x1="12" y1="22.08" x2="12" y2="12" />
        </svg>
      );
    case 'wallet':
      return (
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <rect x="2" y="5" width="20" height="14" rx="2" />
          <path d="M16 12h4" />
        </svg>
      );
  }
}

export function CapabilitiesMatrixSection() {
  return (
    <section className="mp-section" id="capabilities">
      <div className="mp-container">
        <div className="mp-section-header">
          <span className="mp-eyebrow">Full-Stack Capabilities</span>
          <h2 className="mp-section-title">
            Eight core engines shipped in a single binary.
          </h2>
          <p className="mp-section-desc">
            Every layer is built natively in Rust for Midnight Ledger 9, with
            zero Node sidecars required for simulation, auditing, profiling, or
            package management.
          </p>
        </div>

        <div className="mp-cap-grid">
          {CAPABILITIES_MATRIX.map((item) => (
            <Link key={item.id} href={item.href} className="mp-cap-card">
              <div className="mp-cap-top">
                <span className="mp-cap-icon">
                  <CapabilityIcon icon={item.icon} />
                </span>
                <span className="mp-cap-badge">{item.badge}</span>
              </div>
              <h3 className="mp-cap-title">{item.title}</h3>
              <p className="mp-cap-desc">{item.description}</p>
              <span className="mp-cap-link">
                Explore <span aria-hidden="true">→</span>
              </span>
            </Link>
          ))}
        </div>
      </div>
    </section>
  );
}
