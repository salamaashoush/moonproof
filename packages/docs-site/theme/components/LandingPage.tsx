import { AiMcpSection } from './AiMcpSection';
import { ArchitectureDiagram } from './ArchitectureDiagram';
import { BenchmarksSection } from './BenchmarksSection';
import { CapabilitiesMatrixSection } from './CapabilitiesMatrixSection';
import { FinalCtaFooter } from './FinalCtaFooter';
import { HeroSection } from './HeroSection';
import { InspectorShowcaseSection } from './InspectorShowcaseSection';
import { PolyglotTestingSection } from './PolyglotTestingSection';
import { ProofStrip } from './ProofStrip';
import { WorkflowSurfacesSection } from './WorkflowSurfacesSection';

export function LandingPage() {
  return (
    <main className="mp-landing">
      <HeroSection />
      <ProofStrip />
      <WorkflowSurfacesSection />
      <PolyglotTestingSection />
      <InspectorShowcaseSection />
      <ArchitectureDiagram />
      <CapabilitiesMatrixSection />
      <BenchmarksSection />
      <AiMcpSection />
      <FinalCtaFooter />
    </main>
  );
}
