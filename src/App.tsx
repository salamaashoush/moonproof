import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useQuery, useMutation } from "@tanstack/react-query";
import {
  Moon, Sun, Monitor, Play, Download, CheckCircle,
  Shield, Zap, Lock, Activity, Cpu, Database,
  Sparkles, Layers, Globe, Smartphone, MonitorSmartphone,
  Server, Cloud, ArrowRight, Info, Code2, FileKey,
  Timer, MemoryStick, Hash, Binary, ChevronRight
} from "lucide-react";
import { Button } from "./components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle, CardFooter } from "./components/ui/card";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "./components/ui/tabs";
import { Progress } from "./components/ui/progress";
import { Badge } from "./components/ui/badge";
import { Separator } from "./components/ui/separator";
import { useTheme } from "./components/theme-provider";
import { useToast } from "./components/ui/use-toast";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "./components/ui/dialog";
import { Skeleton } from "./components/ui/skeleton";

interface ProofResponse {
  transaction: number[];
  metrics: {
    duration_ms: number;
    peak_memory_kb: number;
    proofs_generated: number;
  };
}

interface ProofRequest {
  transaction: number[];
  networkId: string;
  platformHints: {
    low_memory: boolean;
    background_mode: boolean;
    max_parallel: number | null;
  };
}

interface FeatureCard {
  icon: React.ElementType;
  title: string;
  description: string;
  color: string;
}

function App() {
  const [proofResult, setProofResult] = useState<ProofResponse | null>(null);
  const [progress, setProgress] = useState(0);
  const [showDetails, setShowDetails] = useState(false);
  const [selectedNetwork, setSelectedNetwork] = useState("testnet");
  const { theme, setTheme } = useTheme();
  const { toast } = useToast();
  const [isAnimating, setIsAnimating] = useState(false);

  // Fetch platform info using React Query
  const { data: platformInfo, isLoading: platformLoading, refetch: refetchPlatform } = useQuery({
    queryKey: ['platformInfo'],
    queryFn: async () => {
      const info = await invoke<string>("get_platform_info");
      return info;
    },
    staleTime: 5 * 60 * 1000, // 5 minutes
  });

  // Load parameters mutation
  const loadParamsMutation = useMutation({
    mutationFn: async () => {
      return await invoke("ensure_params_available");
    },
    onSuccess: () => {
      toast({
        title: "✅ Parameters Loaded",
        description: "Proving parameters are ready for use",
      });
    },
    onError: (err) => {
      toast({
        variant: "destructive",
        title: "Failed to load parameters",
        description: `${err}`,
      });
    },
  });

  // Proof generation mutation
  const proofMutation = useMutation({
    mutationFn: async (request: ProofRequest) => {
      setIsAnimating(true);

      // Simulate progress
      const progressInterval = setInterval(() => {
        setProgress(prev => {
          if (prev >= 90) {
            clearInterval(progressInterval);
            return prev;
          }
          return prev + Math.random() * 15;
        });
      }, 500);

      try {
        const result = await invoke<ProofResponse>("prove_transaction", { ...request });
        clearInterval(progressInterval);
        setProgress(100);
        return result;
      } catch (error) {
        clearInterval(progressInterval);
        throw error;
      }
    },
    onSuccess: (data) => {
      setProofResult(data);
      setTimeout(() => {
        setIsAnimating(false);
        setProgress(0);
      }, 1000);
      toast({
        title: "🎉 Proof Generated!",
        description: `Completed in ${data.metrics.duration_ms}ms`,
      });
    },
    onError: (err) => {
      setIsAnimating(false);
      setProgress(0);
      toast({
        variant: "destructive",
        title: "Proof Generation Failed",
        description: `${err}`,
      });
    },
  });

  const testProofGeneration = () => {
    const mockTransaction = new Uint8Array([1, 2, 3, 4, 5]);
    const request: ProofRequest = {
      transaction: Array.from(mockTransaction),
      networkId: selectedNetwork,
      platformHints: {
        low_memory: false,
        background_mode: false,
        max_parallel: null,
      },
    };
    proofMutation.mutate(request);
  };

  const features: FeatureCard[] = [
    {
      icon: Shield,
      title: "Zero-Knowledge Proofs",
      description: "Generate privacy-preserving proofs using PLONK and BLS12-381",
      color: "text-blue-500",
    },
    {
      icon: Zap,
      title: "High Performance",
      description: "Optimized proof generation with parallel processing and caching",
      color: "text-yellow-500",
    },
    {
      icon: Lock,
      title: "Secure & Private",
      description: "Military-grade encryption with shielded transactions",
      color: "text-green-500",
    },
    {
      icon: MonitorSmartphone,
      title: "Cross-Platform",
      description: "Works on desktop, mobile, web, and server environments",
      color: "text-purple-500",
    },
  ];

  const statsCards = [
    {
      icon: Timer,
      label: "Duration",
      value: proofResult ? `${proofResult.metrics.duration_ms}ms` : "--",
      color: "text-blue-500",
    },
    {
      icon: MemoryStick,
      label: "Memory",
      value: proofResult ? `${(proofResult.metrics.peak_memory_kb / 1024).toFixed(2)}MB` : "--",
      color: "text-green-500",
    },
    {
      icon: Hash,
      label: "Proofs",
      value: proofResult ? `${proofResult.metrics.proofs_generated}` : "--",
      color: "text-purple-500",
    },
    {
      icon: Binary,
      label: "Size",
      value: proofResult ? `${proofResult.transaction.length}B` : "--",
      color: "text-orange-500",
    },
  ];

  const ThemeToggle = () => (
    <div className="flex items-center gap-1 p-1 bg-muted rounded-lg">
      <Button
        variant={theme === "light" ? "default" : "ghost"}
        size="icon"
        onClick={() => setTheme("light")}
        className="h-8 w-8"
      >
        <Sun className="h-4 w-4" />
      </Button>
      <Button
        variant={theme === "dark" ? "default" : "ghost"}
        size="icon"
        onClick={() => setTheme("dark")}
        className="h-8 w-8"
      >
        <Moon className="h-4 w-4" />
      </Button>
      <Button
        variant={theme === "system" ? "default" : "ghost"}
        size="icon"
        onClick={() => setTheme("system")}
        className="h-8 w-8"
      >
        <Monitor className="h-4 w-4" />
      </Button>
    </div>
  );

  return (
    <div className="min-h-screen bg-gradient-to-br from-background via-background to-muted/20">
      {/* Mobile-optimized container with safe area insets */}
      <div className="container mx-auto p-4 sm:p-6 max-w-7xl">
        {/* Header with responsive layout */}
        <div className="flex flex-col sm:flex-row justify-between items-start sm:items-center gap-4 mb-8">
          <div className="flex items-center gap-3">
            <div className="p-2 bg-primary/10 rounded-lg">
              <Shield className="h-8 w-8 text-primary" />
            </div>
            <div>
              <h1 className="text-3xl sm:text-4xl font-bold tracking-tight bg-gradient-to-r from-primary to-primary/60 bg-clip-text text-transparent">
                Midnight Prover
              </h1>
              <p className="text-sm sm:text-base text-muted-foreground">
                Zero-Knowledge Proof Engine
              </p>
            </div>
          </div>
          <ThemeToggle />
        </div>

        <Tabs defaultValue="prover" className="space-y-6">
          <TabsList className="grid w-full grid-cols-3 h-auto p-1">
            <TabsTrigger value="prover" className="data-[state=active]:bg-primary data-[state=active]:text-primary-foreground">
              <Zap className="h-4 w-4 mr-2" />
              <span className="hidden sm:inline">Prover</span>
              <span className="sm:hidden">Prove</span>
            </TabsTrigger>
            <TabsTrigger value="dashboard" className="data-[state=active]:bg-primary data-[state=active]:text-primary-foreground">
              <Activity className="h-4 w-4 mr-2" />
              <span className="hidden sm:inline">Dashboard</span>
              <span className="sm:hidden">Stats</span>
            </TabsTrigger>
            <TabsTrigger value="settings" className="data-[state=active]:bg-primary data-[state=active]:text-primary-foreground">
              <Info className="h-4 w-4 mr-2" />
              <span className="hidden sm:inline">Settings</span>
              <span className="sm:hidden">Info</span>
            </TabsTrigger>
          </TabsList>

          <TabsContent value="prover" className="space-y-6 animate-in fade-in-50 duration-500">
            {/* Quick Actions Card */}
            <Card className="border-primary/20">
              <CardHeader>
                <div className="flex items-center gap-2">
                  <div className="p-2 bg-primary/10 rounded-lg">
                    <Sparkles className="h-5 w-5 text-primary" />
                  </div>
                  <div>
                    <CardTitle>Proof Generation</CardTitle>
                    <CardDescription>
                      Generate zero-knowledge proofs for Midnight transactions
                    </CardDescription>
                  </div>
                </div>
              </CardHeader>
              <CardContent className="space-y-6">
                {/* Network Selection */}
                <div className="flex flex-col sm:flex-row gap-2">
                  <Badge
                    variant={selectedNetwork === "mainnet" ? "default" : "outline"}
                    className="cursor-pointer transition-all hover:scale-105"
                    onClick={() => setSelectedNetwork("mainnet")}
                  >
                    <Globe className="h-3 w-3 mr-1" />
                    Mainnet
                  </Badge>
                  <Badge
                    variant={selectedNetwork === "testnet" ? "default" : "outline"}
                    className="cursor-pointer transition-all hover:scale-105"
                    onClick={() => setSelectedNetwork("testnet")}
                  >
                    <Globe className="h-3 w-3 mr-1" />
                    Testnet
                  </Badge>
                </div>

                {/* Action Buttons */}
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <Button
                    onClick={() => loadParamsMutation.mutate()}
                    disabled={loadParamsMutation.isPending}
                    variant="outline"
                    className="h-auto py-3 px-4 justify-start group hover:border-primary transition-all"
                  >
                    <div className="flex items-center w-full">
                      <Download className="h-5 w-5 mr-3 group-hover:animate-bounce" />
                      <div className="text-left">
                        <div className="font-semibold">Load Parameters</div>
                        <div className="text-xs text-muted-foreground">Prepare proving keys</div>
                      </div>
                    </div>
                  </Button>

                  <Button
                    onClick={testProofGeneration}
                    disabled={proofMutation.isPending}
                    className="h-auto py-3 px-4 justify-start group bg-gradient-to-r from-primary to-primary/80 hover:from-primary/90 hover:to-primary/70 transition-all"
                  >
                    <div className="flex items-center w-full">
                      <Play className="h-5 w-5 mr-3 group-hover:animate-pulse" />
                      <div className="text-left">
                        <div className="font-semibold">Generate Proof</div>
                        <div className="text-xs opacity-90">Create ZK proof</div>
                      </div>
                    </div>
                  </Button>
                </div>

                {/* Progress Indicator */}
                {(proofMutation.isPending || isAnimating) && (
                  <div className="space-y-3 animate-in slide-in-from-bottom duration-300">
                    <div className="flex items-center justify-between text-sm">
                      <span className="text-muted-foreground flex items-center gap-2">
                        <Activity className="h-4 w-4 animate-pulse" />
                        Generating proof...
                      </span>
                      <span className="font-mono text-primary">{Math.round(progress)}%</span>
                    </div>
                    <Progress value={progress} className="h-2" />
                  </div>
                )}
              </CardContent>
            </Card>

            {/* Results Grid */}
            {proofResult && (
              <div className="grid grid-cols-2 lg:grid-cols-4 gap-4 animate-in fade-in-50 slide-in-from-bottom duration-500">
                {statsCards.map((stat, index) => (
                  <Card key={index} className="hover:shadow-lg transition-shadow cursor-pointer group" onClick={() => setShowDetails(true)}>
                    <CardContent className="p-4">
                      <div className="flex items-center justify-between">
                        <stat.icon className={`h-5 w-5 ${stat.color} group-hover:scale-110 transition-transform`} />
                        <ChevronRight className="h-4 w-4 text-muted-foreground opacity-0 group-hover:opacity-100 transition-opacity" />
                      </div>
                      <div className="mt-3">
                        <p className="text-2xl font-bold">{stat.value}</p>
                        <p className="text-xs text-muted-foreground">{stat.label}</p>
                      </div>
                    </CardContent>
                  </Card>
                ))}
              </div>
            )}

            {/* Features Grid */}
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              {features.map((feature, index) => (
                <Card key={index} className="group hover:shadow-lg transition-all hover:scale-[1.02] cursor-pointer">
                  <CardHeader>
                    <div className="flex items-start gap-3">
                      <div className="p-2 bg-muted rounded-lg group-hover:bg-primary/10 transition-colors">
                        <feature.icon className={`h-5 w-5 ${feature.color}`} />
                      </div>
                      <div className="flex-1">
                        <CardTitle className="text-base">{feature.title}</CardTitle>
                        <CardDescription className="text-xs mt-1">
                          {feature.description}
                        </CardDescription>
                      </div>
                      <ArrowRight className="h-4 w-4 text-muted-foreground opacity-0 group-hover:opacity-100 transition-opacity" />
                    </div>
                  </CardHeader>
                </Card>
              ))}
            </div>
          </TabsContent>

          <TabsContent value="dashboard" className="space-y-6 animate-in fade-in-50 duration-500">
            {/* Platform Info Card */}
            <Card>
              <CardHeader>
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <div className="p-2 bg-primary/10 rounded-lg">
                      <Cpu className="h-5 w-5 text-primary" />
                    </div>
                    <div>
                      <CardTitle>System Information</CardTitle>
                      <CardDescription>Platform configuration and status</CardDescription>
                    </div>
                  </div>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => refetchPlatform()}
                  >
                    <Activity className="h-4 w-4" />
                  </Button>
                </div>
              </CardHeader>
              <CardContent>
                {platformLoading ? (
                  <div className="space-y-3">
                    <Skeleton className="h-4 w-full" />
                    <Skeleton className="h-4 w-3/4" />
                    <Skeleton className="h-4 w-1/2" />
                  </div>
                ) : (
                  <div className="space-y-4">
                    <div className="p-4 bg-muted/50 rounded-lg font-mono text-sm">
                      <Code2 className="h-4 w-4 inline mr-2 text-primary" />
                      {platformInfo || "No platform information available"}
                    </div>
                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                      <Badge variant="outline" className="justify-center py-2">
                        <Database className="h-3 w-3 mr-1" />
                        Cache Enabled
                      </Badge>
                      <Badge variant="outline" className="justify-center py-2">
                        <Layers className="h-3 w-3 mr-1" />
                        Multi-threaded
                      </Badge>
                      <Badge variant="outline" className="justify-center py-2">
                        <Server className="h-3 w-3 mr-1" />
                        Local Mode
                      </Badge>
                    </div>
                  </div>
                )}
              </CardContent>
            </Card>

            {/* Statistics Cards */}
            <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
              <Card>
                <CardHeader className="pb-3">
                  <CardTitle className="text-sm font-medium text-muted-foreground">
                    Total Proofs Generated
                  </CardTitle>
                </CardHeader>
                <CardContent>
                  <div className="text-2xl font-bold">
                    {proofResult ? "1" : "0"}
                  </div>
                  <p className="text-xs text-muted-foreground mt-1">
                    <span className="text-green-500">↑</span> Ready for more
                  </p>
                </CardContent>
              </Card>

              <Card>
                <CardHeader className="pb-3">
                  <CardTitle className="text-sm font-medium text-muted-foreground">
                    Average Time
                  </CardTitle>
                </CardHeader>
                <CardContent>
                  <div className="text-2xl font-bold">
                    {proofResult ? `${proofResult.metrics.duration_ms}ms` : "--"}
                  </div>
                  <p className="text-xs text-muted-foreground mt-1">
                    Processing time
                  </p>
                </CardContent>
              </Card>

              <Card>
                <CardHeader className="pb-3">
                  <CardTitle className="text-sm font-medium text-muted-foreground">
                    Memory Usage
                  </CardTitle>
                </CardHeader>
                <CardContent>
                  <div className="text-2xl font-bold">
                    {proofResult ? `${(proofResult.metrics.peak_memory_kb / 1024).toFixed(1)}MB` : "--"}
                  </div>
                  <p className="text-xs text-muted-foreground mt-1">
                    Peak memory
                  </p>
                </CardContent>
              </Card>
            </div>
          </TabsContent>

          <TabsContent value="settings" className="space-y-6 animate-in fade-in-50 duration-500">
            {/* About Card */}
            <Card>
              <CardHeader>
                <div className="flex items-center gap-2">
                  <div className="p-2 bg-primary/10 rounded-lg">
                    <Info className="h-5 w-5 text-primary" />
                  </div>
                  <div>
                    <CardTitle>About Midnight Prover</CardTitle>
                    <CardDescription>
                      Zero-Knowledge Proof Generation Engine v0.1.0
                    </CardDescription>
                  </div>
                </div>
              </CardHeader>
              <CardContent className="space-y-6">
                <div className="prose prose-sm dark:prose-invert max-w-none">
                  <p className="text-muted-foreground">
                    Midnight Prover is a cross-platform application for generating zero-knowledge proofs
                    for the Midnight blockchain. Built with Rust and Tauri, it provides high-performance
                    proof generation with platform-specific optimizations.
                  </p>
                </div>

                <Separator />

                {/* Platform Support */}
                <div className="space-y-3">
                  <h4 className="text-sm font-semibold">Platform Support</h4>
                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
                    <Badge variant="outline" className="justify-center py-2">
                      <MonitorSmartphone className="h-3 w-3 mr-1" />
                      Desktop
                    </Badge>
                    <Badge variant="outline" className="justify-center py-2">
                      <Smartphone className="h-3 w-3 mr-1" />
                      Mobile
                    </Badge>
                    <Badge variant="outline" className="justify-center py-2">
                      <Globe className="h-3 w-3 mr-1" />
                      Web
                    </Badge>
                    <Badge variant="outline" className="justify-center py-2">
                      <Server className="h-3 w-3 mr-1" />
                      Server
                    </Badge>
                  </div>
                </div>

                <Separator />

                {/* Key Features */}
                <div className="space-y-3">
                  <h4 className="text-sm font-semibold">Key Features</h4>
                  <div className="grid gap-2">
                    {[
                      { icon: Lock, text: "Privacy-preserving proofs using PLONK" },
                      { icon: Zap, text: "High-performance parallel processing" },
                      { icon: Database, text: "Intelligent key caching system" },
                      { icon: Cloud, text: "Network-agnostic proof generation" },
                      { icon: FileKey, text: "Secure key management" },
                    ].map((item, index) => (
                      <div key={index} className="flex items-center gap-3 p-2 rounded-lg hover:bg-muted/50 transition-colors">
                        <item.icon className="h-4 w-4 text-primary" />
                        <span className="text-sm">{item.text}</span>
                      </div>
                    ))}
                  </div>
                </div>

                <Separator />

                {/* Technical Stack */}
                <div className="space-y-3">
                  <h4 className="text-sm font-semibold">Technical Stack</h4>
                  <div className="flex flex-wrap gap-2">
                    <Badge>Rust</Badge>
                    <Badge>Tauri</Badge>
                    <Badge>React</Badge>
                    <Badge>TypeScript</Badge>
                    <Badge>TailwindCSS</Badge>
                    <Badge>PLONK</Badge>
                    <Badge>BLS12-381</Badge>
                  </div>
                </div>
              </CardContent>
              <CardFooter className="text-xs text-muted-foreground">
                Built with Midnight SDK • © 2024 Midnight Network
              </CardFooter>
            </Card>
          </TabsContent>
        </Tabs>

        {/* Details Dialog */}
        <Dialog open={showDetails} onOpenChange={setShowDetails}>
          <DialogContent className="max-w-md">
            <DialogHeader>
              <DialogTitle className="flex items-center gap-2">
                <CheckCircle className="h-5 w-5 text-green-500" />
                Proof Details
              </DialogTitle>
              <DialogDescription>
                Detailed information about the generated proof
              </DialogDescription>
            </DialogHeader>
            {proofResult && (
              <div className="space-y-4">
                <div className="grid gap-3">
                  {statsCards.map((stat, index) => (
                    <div key={index} className="flex items-center justify-between p-3 bg-muted/50 rounded-lg">
                      <div className="flex items-center gap-3">
                        <stat.icon className={`h-4 w-4 ${stat.color}`} />
                        <span className="text-sm font-medium">{stat.label}</span>
                      </div>
                      <span className="font-mono text-sm">{stat.value}</span>
                    </div>
                  ))}
                </div>
                <Separator />
                <div className="space-y-2">
                  <p className="text-sm font-medium">Network</p>
                  <Badge>{selectedNetwork}</Badge>
                </div>
                <div className="space-y-2">
                  <p className="text-sm font-medium">Transaction Hash</p>
                  <code className="text-xs bg-muted p-2 rounded block break-all">
                    0x{proofResult.transaction.slice(0, 8).map(b => b.toString(16).padStart(2, '0')).join('')}...
                  </code>
                </div>
              </div>
            )}
          </DialogContent>
        </Dialog>
      </div>
    </div>
  );
}

export default App;