import { useState, useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useToast } from './ui/use-toast'
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from './ui/card'
import { Button } from './ui/button'
import { Badge } from './ui/badge'
import { Separator } from './ui/separator'
import { Progress } from './ui/progress'
import { Alert, AlertDescription } from './ui/alert'
import {
  AlertTriangle,
  CheckCircle,
  Clock,
  Database,
  FileCode,
  Loader2,
  Shield,
  X,
} from 'lucide-react'

interface TransactionDetails {
  proof_type: string
  endpoint: string
  data_size: number
  timestamp: string
  network_id?: string
}

export function TransactionReview() {
  const [details, setDetails] = useState<TransactionDetails | null>(null)
  const [isProcessing, setIsProcessing] = useState(false)
  const [progress, setProgress] = useState(0)
  const { toast } = useToast()

  useEffect(() => {
    // Load initial transaction details
    loadTransactionDetails()

    // Listen for transaction review events
    const unlisten = listen<TransactionDetails>('transaction-review', (event) => {
      setDetails(event.payload)
    })

    return () => {
      unlisten.then(fn => fn())
    }
  }, [])

  const loadTransactionDetails = async () => {
    try {
      const result = await invoke<TransactionDetails | null>('get_transaction_details')
      if (result) {
        setDetails(result)
      }
    } catch (error) {
      console.error('Failed to load transaction details:', error)
      toast({
        variant: 'destructive',
        title: 'Error',
        description: 'Failed to load transaction details',
      })
    }
  }

  const handleApprove = async () => {
    if (isProcessing) return
    setIsProcessing(true)

    // Simulate progress
    const progressInterval = setInterval(() => {
      setProgress(prev => {
        if (prev >= 90) {
          clearInterval(progressInterval)
          return prev
        }
        return prev + Math.random() * 15
      })
    }, 500)

    try {
      await invoke('approve_transaction')
      setProgress(100)
      toast({
        title: 'Transaction Approved',
        description: 'Proof generation has started',
      })
      // Window will be closed by the backend
    } catch (error) {
      clearInterval(progressInterval)
      console.error('Failed to approve transaction:', error)
      toast({
        variant: 'destructive',
        title: 'Approval Failed',
        description: String(error),
      })
      setIsProcessing(false)
      setProgress(0)
    }
  }

  const handleReject = async () => {
    if (isProcessing) return
    setIsProcessing(true)

    try {
      await invoke('reject_transaction')
      toast({
        title: 'Transaction Rejected',
        description: 'The proof request has been denied',
      })
      // Window will be closed by the backend
    } catch (error) {
      console.error('Failed to reject transaction:', error)
      toast({
        variant: 'destructive',
        title: 'Rejection Failed',
        description: String(error),
      })
      setIsProcessing(false)
    }
  }

  const formatTimestamp = (timestamp: string) => {
    try {
      return new Date(timestamp).toLocaleString()
    } catch {
      return timestamp
    }
  }

  const formatDataSize = (bytes: number) => {
    if (bytes < 1024) return `${bytes} bytes`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(2)} KB`
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`
  }

  if (!details) {
    return (
      <div className="min-h-screen bg-background flex items-center justify-center p-6">
        <Card className="max-w-md w-full">
          <CardContent className="pt-6">
            <div className="flex flex-col items-center justify-center space-y-4">
              <Loader2 className="h-8 w-8 animate-spin text-primary" />
              <p className="text-muted-foreground">Loading transaction details...</p>
            </div>
          </CardContent>
        </Card>
      </div>
    )
  }

  return (
    <div className="min-h-screen bg-gradient-to-br from-background via-background to-muted/20 flex items-center justify-center p-6">
      <Card className="max-w-2xl w-full shadow-2xl">
        <CardHeader className="space-y-4">
          <div className="flex items-start justify-between">
            <div className="flex items-center gap-3">
              <div className="p-2 bg-primary/10 rounded-lg">
                <Shield className="h-6 w-6 text-primary" />
              </div>
              <div>
                <CardTitle className="text-2xl">Transaction Review Required</CardTitle>
                <CardDescription>
                  A DApp is requesting to generate a proof
                </CardDescription>
              </div>
            </div>
            <Badge variant="outline" className="mt-1">
              <Clock className="h-3 w-3 mr-1" />
              Pending
            </Badge>
          </div>

          <Alert className="border-yellow-500/50 bg-yellow-50/10">
            <AlertTriangle className="h-4 w-4 text-yellow-600" />
            <AlertDescription className="text-sm">
              <strong>Caution:</strong> Only approve transactions from trusted DApps.
              This action will generate a cryptographic proof that may be submitted to the blockchain.
            </AlertDescription>
          </Alert>
        </CardHeader>

        <CardContent className="space-y-6">
          {/* Transaction Details */}
          <div className="space-y-4">
            <h3 className="text-sm font-semibold text-muted-foreground uppercase tracking-wider">
              Transaction Details
            </h3>
            <div className="bg-muted/50 rounded-lg p-4 space-y-3">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2">
                  <FileCode className="h-4 w-4 text-muted-foreground" />
                  <span className="text-sm font-medium">Proof Type</span>
                </div>
                <Badge>{details.proof_type}</Badge>
              </div>

              <Separator />

              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2">
                  <Shield className="h-4 w-4 text-muted-foreground" />
                  <span className="text-sm font-medium">Endpoint</span>
                </div>
                <code className="text-xs bg-background px-2 py-1 rounded">
                  {details.endpoint}
                </code>
              </div>

              <Separator />

              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2">
                  <Database className="h-4 w-4 text-muted-foreground" />
                  <span className="text-sm font-medium">Data Size</span>
                </div>
                <span className="text-sm text-muted-foreground">
                  {formatDataSize(details.data_size)}
                </span>
              </div>

              <Separator />

              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2">
                  <Clock className="h-4 w-4 text-muted-foreground" />
                  <span className="text-sm font-medium">Timestamp</span>
                </div>
                <span className="text-sm text-muted-foreground">
                  {formatTimestamp(details.timestamp)}
                </span>
              </div>

              {details.network_id && (
                <>
                  <Separator />
                  <div className="flex items-center justify-between">
                    <span className="text-sm font-medium">Network</span>
                    <Badge variant="outline">{details.network_id}</Badge>
                  </div>
                </>
              )}
            </div>
          </div>

          {/* Progress Indicator */}
          {isProcessing && progress > 0 && (
            <div className="space-y-3 animate-in slide-in-from-bottom duration-300">
              <div className="flex items-center justify-between text-sm">
                <span className="text-muted-foreground flex items-center gap-2">
                  <Loader2 className="h-4 w-4 animate-spin" />
                  Generating proof...
                </span>
                <span className="font-mono text-primary">{Math.round(progress)}%</span>
              </div>
              <Progress value={progress} className="h-2" />
            </div>
          )}
        </CardContent>

        <CardFooter className="flex gap-3 pt-6">
          <Button
            variant="outline"
            onClick={handleReject}
            disabled={isProcessing}
            className="flex-1"
          >
            <X className="h-4 w-4 mr-2" />
            Reject
          </Button>
          <Button
            onClick={handleApprove}
            disabled={isProcessing}
            className="flex-1 bg-gradient-to-r from-primary to-primary/80"
          >
            {isProcessing ? (
              <>
                <Loader2 className="h-4 w-4 mr-2 animate-spin" />
                Processing...
              </>
            ) : (
              <>
                <CheckCircle className="h-4 w-4 mr-2" />
                Approve & Generate Proof
              </>
            )}
          </Button>
        </CardFooter>
      </Card>
    </div>
  )
}