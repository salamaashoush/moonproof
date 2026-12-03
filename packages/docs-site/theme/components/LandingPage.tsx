import { AiMcpSection } from './AiMcpSection';
import { ArchitectureDiagram } from './ArchitectureDiagram';
import { BenchmarksSection } from './BenchmarksSection';
import { FinalCtaFooter } from './FinalCtaFooter';
import { HeroSection } from './HeroSection';
import { InspectorShowcaseSection } from './InspectorShowcaseSection';
import { PlaygroundEditorsSection } from './PlaygroundEditorsSection';
import { PolyglotTestingSection } from './PolyglotTestingSection';
import { ProofStrip } from './ProofStrip';
import { WalletStackSection } from './WalletStackSection';
import { WorkflowSurfacesSection } from './WorkflowSurfacesSection';

export function LandingPage() {
  return (
    <main className="mp-landing">
      <HeroSection />
      <ProofStrip />
      <WorkflowSurfacesSection />
      <WalletStackSection />
      <PlaygroundEditorsSection />
      <PolyglotTestingSection />
      <InspectorShowcaseSection />
      <ArchitectureDiagram />
      <BenchmarksSection />
      <AiMcpSection />
      <FinalCtaFooter />
    </main>
  );
}
