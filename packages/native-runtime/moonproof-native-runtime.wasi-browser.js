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
export const DeployedCounter = __napiModule.exports.DeployedCounter
export const DeployedFromIr = __napiModule.exports.DeployedFromIr
export const DeployedMint = __napiModule.exports.DeployedMint
export const DeployedRegistry = __napiModule.exports.DeployedRegistry
export const DeployedVault = __napiModule.exports.DeployedVault
export const FacadeWalletProvider = __napiModule.exports.FacadeWalletProvider
export const FileSystemZkConfigProvider = __napiModule.exports.FileSystemZkConfigProvider
export const IndexerPublicDataProvider = __napiModule.exports.IndexerPublicDataProvider
export const InMemoryPrivateStateProvider = __napiModule.exports.InMemoryPrivateStateProvider
export const JsLoggerProvider = __napiModule.exports.JsLoggerProvider
export const JsMidnightProvider = __napiModule.exports.JsMidnightProvider
export const JsPrivateStateProvider = __napiModule.exports.JsPrivateStateProvider
export const JsProofProvider = __napiModule.exports.JsProofProvider
export const JsPublicDataProvider = __napiModule.exports.JsPublicDataProvider
export const JsWalletProvider = __napiModule.exports.JsWalletProvider
export const JsWitnesses = __napiModule.exports.JsWitnesses
export const JsZkConfigProvider = __napiModule.exports.JsZkConfigProvider
export const MaintenanceFeeBalancingConfig = __napiModule.exports.MaintenanceFeeBalancingConfig
export const MoonproofProofProvider = __napiModule.exports.MoonproofProofProvider
export const NodeClientMidnightProvider = __napiModule.exports.NodeClientMidnightProvider
export const RuntimeIrHandle = __napiModule.exports.RuntimeIrHandle
export const addressToHex = __napiModule.exports.addressToHex
export const contractAddressToHex = __napiModule.exports.contractAddressToHex
export const decodeContractStateHex = __napiModule.exports.decodeContractStateHex
export const deployCounter = __napiModule.exports.deployCounter
export const deployFromIr = __napiModule.exports.deployFromIr
export const deployMint = __napiModule.exports.deployMint
export const deployRegistry = __napiModule.exports.deployRegistry
export const deployVault = __napiModule.exports.deployVault
export const encodeContractStateHex = __napiModule.exports.encodeContractStateHex
export const findDeployedCounter = __napiModule.exports.findDeployedCounter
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
