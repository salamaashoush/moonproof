import { PROOF_METRICS } from '../data/landingData';

export function ProofStrip() {
  return (
    <section className="mp-proof" aria-label="Verified framework metrics">
      <div className="mp-container">
        <div className="mp-proof-grid">
          {PROOF_METRICS.map((metric) => (
            <div key={metric.label} className="mp-proof-cell">
              <div className="mp-proof-value">{metric.value}</div>
              <div className="mp-proof-label">{metric.label}</div>
              <p className="mp-proof-detail">{metric.detail}</p>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}
