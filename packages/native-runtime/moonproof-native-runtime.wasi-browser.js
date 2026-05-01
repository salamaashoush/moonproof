import {
  createOnMessage as __wasmCreateOnMessageForFsProxy,
  getDefaultContext as __emnapiGetDefaultContext,
  instantiateNapiModule as __emnapiInstantiateNapiModule,
  WASI as __WASI,
} from '@napi-rs/wasm-runtime'



const __wasi = new __WASI({
  version: 'preview1',
})

const __wasmUrl = new URL('./moonproof-native-runtime.wasm32-wasi.wasm', import.meta.url).href
const __emnapiContext = __emnapiGetDefaultContext()


const __sharedMemory = new WebAssembly.Memory({
  initial: 4000,
  maximum: 65536,
  shared: true,
})

const __wasmFile = await fetch(__wasmUrl).then((res) => res.arrayBuffer())

const {
  instance: __napiInstance,
  module: __wasiModule,
  napiModule: __napiModule,
} = await __emnapiInstantiateNapiModule(__wasmFile, {
  context: __emnapiContext,
  asyncWorkPoolSize: 4,
  wasi: __wasi,
  onCreateWorker() {
    const worker = new Worker(new URL('./wasi-worker-browser.mjs', import.meta.url), {
      type: 'module',
    })


    return worker
  },
  overwriteImports(importObject) {
    importObject.env = {
      ...importObject.env,
      ...importObject.napi,
      ...importObject.emnapi,
      memory: __sharedMemory,
    }
    return importObject
  },
  beforeInit({ instance }) {
    for (const name of Object.keys(instance.exports)) {
      if (name.startsWith('__napi_register__')) {
        instance.exports[name]()
      }
    }
  },
})
export default __napiModule.exports
export const ContractProviders = __napiModule.exports.ContractProviders
export const ContractProvidersBuilder = __napiModule.exports.ContractProvidersBuilder
export const DeployedFromIr = __napiModule.exports.DeployedFromIr
export const FacadeWalletProvider = __napiModule.exports.FacadeWalletProvider
export const FileSystemZkConfigProvider = __napiModule.exports.FileSystemZkConfigProvider
export const FinalizedTx = __napiModule.exports.FinalizedTx
export const IndexerPublicDataProvider = __napiModule.exports.IndexerPublicDataProvider
export const InMemoryPrivateStateProvider = __napiModule.exports.InMemoryPrivateStateProvider
export const LoggerProvider = __napiModule.exports.LoggerProvider
export const MaintenanceFeeBalancingConfig = __napiModule.exports.MaintenanceFeeBalancingConfig
export const MidnightProvider = __napiModule.exports.MidnightProvider
export const MoonproofProofProvider = __napiModule.exports.MoonproofProofProvider
export const NodeClientMidnightProvider = __napiModule.exports.NodeClientMidnightProvider
export const PrivateStateProvider = __napiModule.exports.PrivateStateProvider
export const ProofProvider = __napiModule.exports.ProofProvider
export const ProvenTx = __napiModule.exports.ProvenTx
export const PublicDataProvider = __napiModule.exports.PublicDataProvider
export const RuntimeIrHandle = __napiModule.exports.RuntimeIrHandle
export const UnprovenTx = __napiModule.exports.UnprovenTx
export const WalletProvider = __napiModule.exports.WalletProvider
export const Witnesses = __napiModule.exports.Witnesses
export const ZkConfigProvider = __napiModule.exports.ZkConfigProvider
export const addressToHex = __napiModule.exports.addressToHex
export const BuildErrorCode = __napiModule.exports.BuildErrorCode
export const contractAddressToHex = __napiModule.exports.contractAddressToHex
export const decodeContractStateHex = __napiModule.exports.decodeContractStateHex
export const deployFromIr = __napiModule.exports.deployFromIr
export const encodeContractStateHex = __napiModule.exports.encodeContractStateHex
export const findDeployedFromIr = __napiModule.exports.findDeployedFromIr
export const ImportConflictStrategy = __napiModule.exports.ImportConflictStrategy
export const SegmentStatus = __napiModule.exports.SegmentStatus
export const submitInsertVerifierKeyTx = __napiModule.exports.submitInsertVerifierKeyTx
export const submitRemoveVerifierKeyTx = __napiModule.exports.submitRemoveVerifierKeyTx
export const submitReplaceAuthorityTx = __napiModule.exports.submitReplaceAuthorityTx
export const ttlOneHourSecs = __napiModule.exports.ttlOneHourSecs
export const TxStatus = __napiModule.exports.TxStatus
export const txStatusIsSuccess = __napiModule.exports.txStatusIsSuccess
export const typeDescriptorKind = __napiModule.exports.typeDescriptorKind
export const typeDescriptorName = __napiModule.exports.typeDescriptorName
export const version = __napiModule.exports.version
