import { useState, useEffect } from 'react';
import { Play, Download, Activity, Timer, MemoryStick, Hash, FileCheck, Loader2 } from 'lucide-react';
import { Button } from '../ui/button';
import { Progress } from '../ui/progress';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../ui/select';
import { Textarea } from '../ui/textarea';
import { Label } from '../ui/label';
import { useNetworks } from '../../hooks/useNetworkQueries';
import { useGenerateProof, useLoadParams } from '../../hooks/useProofQueries';
import { useToast } from '../ui/use-toast';

export function ProverView() {
  const [selectedNetworkId, setSelectedNetworkId] = useState<string>("");
  const [transactionData, setTransactionData] = useState("");
  const [progress, setProgress] = useState(0);
  const { toast } = useToast();

  // Use TanStack Query hooks
  const { data: networks = [], isLoading: isLoadingNetworks } = useNetworks();
  const loadParamsMutation = useLoadParams();
  const generateProofMutation = useGenerateProof();

  // Set default network when networks are loaded
  useEffect(() => {
    if (networks.length > 0 && !selectedNetworkId) {
      const defaultNetwork = networks.find(n => n.is_default);
      if (defaultNetwork && defaultNetwork.id) {
        setSelectedNetworkId(defaultNetwork.id.toString());
      } else if (networks[0]?.id) {
        // If no default, select the first network
        setSelectedNetworkId(networks[0].id.toString());
      }
    }
  }, [networks, selectedNetworkId]);

  const handleGenerateProof = async () => {
    if (!transactionData.trim()) {
      toast({
        variant: 'destructive',
        title: 'Missing Data',
        description: 'Please enter transaction data',
      });
      return;
    }

    if (!selectedNetworkId) {
      toast({
        variant: 'destructive',
        title: 'No Network Selected',
        description: 'Please select a network',
      });
      return;
    }

    // Parse the transaction data if it's JSON, otherwise use as string
    let txData;
    try {
      txData = JSON.parse(transactionData);
    } catch {
      // If not valid JSON, convert string to byte array
      txData = new TextEncoder().encode(transactionData);
    }

    // Convert to Uint8Array if needed
    const transaction = txData instanceof Uint8Array
      ? txData
      : new Uint8Array(Array.isArray(txData) ? txData : [1, 2, 3, 4, 5]);

    // Find the selected network
    const network = networks.find(n => n.id?.toString() === selectedNetworkId);
    if (!network) {
      toast({
        variant: 'destructive',
        title: 'Network Not Found',
        description: 'Selected network could not be found',
      });
      return;
    }

    const networkId = network.chain_id || selectedNetworkId;
    const networkName = network.name;

    // Start progress animation
    setProgress(0);
    const interval = setInterval(() => {
      setProgress(prev => {
        if (prev >= 90) {
          clearInterval(interval);
          return prev;
        }
        return prev + 10;
      });
    }, 200);

    try {
      await generateProofMutation.mutateAsync({
        transaction,
        networkId,
        networkName
      });
      setProgress(100);
      setTimeout(() => setProgress(0), 500);
    } catch (error) {
      clearInterval(interval);
      setProgress(0);
    }
  };

  return (
    <div className="h-full p-4 md:p-6 space-y-6">
      {/* Header */}
      <div>
        <h2 className="text-2xl font-bold">Proof Generation</h2>
        <p className="text-muted-foreground mt-1">Generate zero-knowledge proofs for transactions</p>
      </div>

      {/* Controls Section */}
      <div className="space-y-4">
        <div className="space-y-2">
          <Label>Network</Label>
          <Select
            value={selectedNetworkId}
            onValueChange={setSelectedNetworkId}
            disabled={isLoadingNetworks}
          >
            <SelectTrigger className="w-full md:w-64">
              <SelectValue placeholder={isLoadingNetworks ? "Loading networks..." : "Select network"}>
                {isLoadingNetworks && (
                  <div className="flex items-center gap-2">
                    <Loader2 className="h-4 w-4 animate-spin" />
                    <span>Loading networks...</span>
                  </div>
                )}
              </SelectValue>
            </SelectTrigger>
            <SelectContent>
              {networks.map((network) => (
                <SelectItem key={network.id} value={network.id?.toString() || ''}>
                  {network.name} {network.is_default && '(Default)'}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        {/* Transaction Data Input */}
        <div className="space-y-2">
          <Label htmlFor="transaction-data">Transaction Data</Label>
          <Textarea
            id="transaction-data"
            placeholder="Paste your transaction data here (JSON array or hex string)"
            value={transactionData}
            onChange={(e) => setTransactionData(e.target.value)}
            className="min-h-[120px] font-mono text-sm"
          />
          <p className="text-xs text-muted-foreground">
            Enter transaction data as JSON array (e.g., [1,2,3,4,5]) or hex string
          </p>
        </div>

        {/* Action Buttons */}
        <div className="flex flex-col sm:flex-row gap-3">
          <Button
            onClick={() => loadParamsMutation.mutate()}
            disabled={loadParamsMutation.isPending}
            variant="outline"
            className="flex-1"
          >
            {loadParamsMutation.isPending ? (
              <>
                <Loader2 className="h-4 w-4 mr-2 animate-spin" />
                Loading...
              </>
            ) : (
              <>
                <Download className="h-4 w-4 mr-2" />
                Load Parameters
              </>
            )}
          </Button>
          <Button
            onClick={handleGenerateProof}
            disabled={generateProofMutation.isPending || !transactionData.trim() || !selectedNetworkId}
            className="flex-1"
          >
            {generateProofMutation.isPending ? (
              <>
                <Loader2 className="h-4 w-4 mr-2 animate-spin" />
                Generating...
              </>
            ) : (
              <>
                <Play className="h-4 w-4 mr-2" />
                Generate Proof
              </>
            )}
          </Button>
        </div>

        {/* Progress */}
        {(generateProofMutation.isPending || progress > 0) && (
          <div className="space-y-2">
            <div className="flex items-center justify-between text-sm">
              <span className="flex items-center gap-2 text-muted-foreground">
                <Activity className="h-3 w-3 animate-pulse" />
                Generating proof...
              </span>
              <span className="font-mono">{Math.round(progress)}%</span>
            </div>
            <Progress value={progress} className="h-2" />
          </div>
        )}
      </div>

      {/* Results Section */}
      {generateProofMutation.data && (
        <div className="space-y-4 border-t pt-4">
          <h3 className="font-semibold">Proof Results</h3>

          <div className="grid grid-cols-2 gap-4">
            <div className="bg-card p-4 rounded-lg border">
              <div className="flex items-center gap-2 text-muted-foreground mb-2">
                <Timer className="h-4 w-4" />
                <span className="text-sm">Duration</span>
              </div>
              <p className="text-2xl font-mono">{generateProofMutation.data.metrics.duration_ms}ms</p>
            </div>

            <div className="bg-card p-4 rounded-lg border">
              <div className="flex items-center gap-2 text-muted-foreground mb-2">
                <MemoryStick className="h-4 w-4" />
                <span className="text-sm">Memory</span>
              </div>
              <p className="text-2xl font-mono">
                {(generateProofMutation.data.metrics.peak_memory_kb / 1024).toFixed(1)}MB
              </p>
            </div>

            <div className="bg-card p-4 rounded-lg border">
              <div className="flex items-center gap-2 text-muted-foreground mb-2">
                <Hash className="h-4 w-4" />
                <span className="text-sm">Proofs</span>
              </div>
              <p className="text-2xl font-mono">{generateProofMutation.data.metrics.proofs_generated}</p>
            </div>

            <div className="bg-card p-4 rounded-lg border">
              <div className="flex items-center gap-2 text-muted-foreground mb-2">
                <FileCheck className="h-4 w-4" />
                <span className="text-sm">Size</span>
              </div>
              <p className="text-2xl font-mono">{generateProofMutation.data.transaction.length}B</p>
            </div>
          </div>

          <div className="bg-muted/50 p-4 rounded-lg">
            <p className="text-xs font-mono break-all">
              0x{Array.from(generateProofMutation.data.transaction.slice(0, 8)).map((b: number) => b.toString(16).padStart(2, '0')).join('')}...
            </p>
          </div>
        </div>
      )}
    </div>
  );
}