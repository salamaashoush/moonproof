import {
  createOnMessage as __wasmCreateOnMessageForFsProxy,
  getDefaultContext as __emnapiGetDefaultContext,
  instantiateNapiModule as __emnapiInstantiateNapiModule,
  WASI as __WASI,
} from '@napi-rs/wasm-runtime'



const __wasi = new __WASI({
  version: 'preview1',
})

const __wasmUrl = new URL('./moonproof-node-indexer.wasm32-wasi.wasm', import.meta.url).href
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
    const worker = new Worker(new URL('@moonproof/node-indexer-wasm32-wasi/wasi-worker-browser.mjs', import.meta.url), {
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
export const BlockStream = __napiModule.exports.BlockStream
export const ContractActionStream = __napiModule.exports.ContractActionStream
export const DustGenerationsStream = __napiModule.exports.DustGenerationsStream
export const DustLedgerEventStream = __napiModule.exports.DustLedgerEventStream
export const DustNullifierStream = __napiModule.exports.DustNullifierStream
export const IndexerClient = __napiModule.exports.IndexerClient
export const ShieldedNullifierStream = __napiModule.exports.ShieldedNullifierStream
export const ShieldedTxStream = __napiModule.exports.ShieldedTxStream
export const UnshieldedTxStream = __napiModule.exports.UnshieldedTxStream
export const ZswapLedgerEventStream = __napiModule.exports.ZswapLedgerEventStream
export const openBlockSubscription = __napiModule.exports.openBlockSubscription
export const openContractActionSubscription = __napiModule.exports.openContractActionSubscription
export const openDustGenerationsSubscription = __napiModule.exports.openDustGenerationsSubscription
export const openDustLedgerEventSubscription = __napiModule.exports.openDustLedgerEventSubscription
export const openDustNullifierSubscription = __napiModule.exports.openDustNullifierSubscription
export const openShieldedNullifierSubscription = __napiModule.exports.openShieldedNullifierSubscription
export const openShieldedTxSubscription = __napiModule.exports.openShieldedTxSubscription
export const openUnshieldedTxSubscription = __napiModule.exports.openUnshieldedTxSubscription
export const openZswapLedgerEventSubscription = __napiModule.exports.openZswapLedgerEventSubscription
export const version = __napiModule.exports.version
