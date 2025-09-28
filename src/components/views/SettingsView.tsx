import { Info } from 'lucide-react';

export function SettingsView() {
  return (
    <div className="h-full p-4 md:p-6 space-y-6">
      {/* Header */}
      <div>
        <h2 className="text-2xl font-bold">Settings</h2>
        <p className="text-muted-foreground mt-1">Application information and configuration</p>
      </div>

      {/* App Info */}
      <div className="space-y-4">
        <div className="bg-card border rounded-lg p-4 space-y-4">
          <div className="flex items-center gap-2">
            <Info className="h-5 w-5 text-primary" />
            <h3 className="font-semibold">About Midnight Prover</h3>
          </div>

          <div className="space-y-3">
            <InfoRow label="Version" value="0.1.0" />
            <InfoRow label="Environment" value="Tauri Desktop" />
            <InfoRow label="Platform" value="Cross-platform" />
            <InfoRow label="Proof System" value="PLONK with BLS12-381" />
          </div>
        </div>

        {/* Technical Details */}
        <div className="bg-card border rounded-lg p-4 space-y-4">
          <h3 className="font-semibold">Technical Details</h3>

          <div className="space-y-2">
            <DetailItem
              label="Zero-Knowledge Proofs"
              description="Privacy-preserving proof generation using PLONK"
            />
            <DetailItem
              label="Performance"
              description="Multi-threaded processing with intelligent caching"
            />
            <DetailItem
              label="Security"
              description="Secure key management with encrypted storage"
            />
            <DetailItem
              label="Networks"
              description="Support for mainnet and testnet environments"
            />
          </div>
        </div>

        {/* Footer */}
        <div className="text-center pt-4 text-sm text-muted-foreground">
          <p>Built with Midnight SDK</p>
          <p className="mt-1">© 2024 Midnight Network</p>
        </div>
      </div>
    </div>
  );
}

interface InfoRowProps {
  label: string;
  value: string;
}

function InfoRow({ label, value }: InfoRowProps) {
  return (
    <div className="flex justify-between">
      <span className="text-sm text-muted-foreground">{label}</span>
      <span className="text-sm font-medium">{value}</span>
    </div>
  );
}

interface DetailItemProps {
  label: string;
  description: string;
}

function DetailItem({ label, description }: DetailItemProps) {
  return (
    <div>
      <p className="text-sm font-medium">{label}</p>
      <p className="text-xs text-muted-foreground mt-0.5">{description}</p>
    </div>
  );
}