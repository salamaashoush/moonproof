import {
  createOnMessage as __wasmCreateOnMessageForFsProxy,
  getDefaultContext as __emnapiGetDefaultContext,
  instantiateNapiModule as __emnapiInstantiateNapiModule,
  WASI as __WASI,
} from '@napi-rs/wasm-runtime'



const __wasi = new __WASI({
  version: 'preview1',
})

const __wasmUrl = new URL('./moonproof-node-wallet.wasm32-wasi.wasm', import.meta.url).href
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
    const worker = new Worker(new URL('@moonproof/node-wallet-wasm32-wasi/wasi-worker-browser.mjs', import.meta.url), {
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
export const DustAddress = __napiModule.exports.DustAddress
export const DustParameters = __napiModule.exports.DustParameters
export const DustPublicKey = __napiModule.exports.DustPublicKey
export const DustSecretKey = __napiModule.exports.DustSecretKey
export const DustState = __napiModule.exports.DustState
export const FacadeState = __napiModule.exports.FacadeState
export const HdWallet = __napiModule.exports.HdWallet
export const HDWallet = __napiModule.exports.HDWallet
export const MidnightBech32M = __napiModule.exports.MidnightBech32M
export const MidnightBech32m = __napiModule.exports.MidnightBech32m
export const ShieldedAddress = __napiModule.exports.ShieldedAddress
export const ShieldedCoinPublicKey = __napiModule.exports.ShieldedCoinPublicKey
export const ShieldedEncryptionPublicKey = __napiModule.exports.ShieldedEncryptionPublicKey
export const ShieldedEncryptionSecretKey = __napiModule.exports.ShieldedEncryptionSecretKey
export const ShieldedState = __napiModule.exports.ShieldedState
export const UnshieldedAddress = __napiModule.exports.UnshieldedAddress
export const UnshieldedState = __napiModule.exports.UnshieldedState
export const Wallet = __napiModule.exports.Wallet
export const ZswapSecretKeys = __napiModule.exports.ZswapSecretKeys
export const amountAbs = __napiModule.exports.amountAbs
export const amountCheckedAdd = __napiModule.exports.amountCheckedAdd
export const amountCheckedMul = __napiModule.exports.amountCheckedMul
export const amountCheckedNeg = __napiModule.exports.amountCheckedNeg
export const amountCheckedSub = __napiModule.exports.amountCheckedSub
export const amountFromI128 = __napiModule.exports.amountFromI128
export const amountFromU128 = __napiModule.exports.amountFromU128
export const amountIsNegative = __napiModule.exports.amountIsNegative
export const amountIsPositive = __napiModule.exports.amountIsPositive
export const amountIsZero = __napiModule.exports.amountIsZero
export const amountTryToI128 = __napiModule.exports.amountTryToI128
export const amountTryToU128 = __napiModule.exports.amountTryToU128
export const balanceDustFee = __napiModule.exports.balanceDustFee
export const buildDeregistrationRecipe = __napiModule.exports.buildDeregistrationRecipe
export const buildInitSwapRecipe = __napiModule.exports.buildInitSwapRecipe
export const buildRegistrationRecipe = __napiModule.exports.buildRegistrationRecipe
export const buildTransferRecipe = __napiModule.exports.buildTransferRecipe
export const decodeUnshieldedAddress = __napiModule.exports.decodeUnshieldedAddress
export const encodeShieldedAddress = __napiModule.exports.encodeShieldedAddress
export const encodeUnshieldedAddress = __napiModule.exports.encodeUnshieldedAddress
export const facadeProgressIsCompleteWithin = __napiModule.exports.facadeProgressIsCompleteWithin
export const facadeProgressIsConnected = __napiModule.exports.facadeProgressIsConnected
export const facadeProgressIsStrictlyComplete = __napiModule.exports.facadeProgressIsStrictlyComplete
export const facadeProgressMaxHighestIndex = __napiModule.exports.facadeProgressMaxHighestIndex
export const facadeProgressMinAppliedIndex = __napiModule.exports.facadeProgressMinAppliedIndex
export const fetchChainParameters = __napiModule.exports.fetchChainParameters
export const finalizeUnprovenTransaction = __napiModule.exports.finalizeUnprovenTransaction
export const foldDustEvents = __napiModule.exports.foldDustEvents
export const foldShieldedTicks = __napiModule.exports.foldShieldedTicks
export const foldUnshieldedTicks = __napiModule.exports.foldUnshieldedTicks
export const genesisMintWalletSeedHex = __napiModule.exports.genesisMintWalletSeedHex
export const listNetworkPresets = __napiModule.exports.listNetworkPresets
export const makeTokenType = __napiModule.exports.makeTokenType
export const networkFaucetUrl = __napiModule.exports.networkFaucetUrl
export const networkIdCustom = __napiModule.exports.networkIdCustom
export const networkIdDevNet = __napiModule.exports.networkIdDevNet
export const networkIdMainNet = __napiModule.exports.networkIdMainNet
export const networkIdPreProd = __napiModule.exports.networkIdPreProd
export const networkIdPreview = __napiModule.exports.networkIdPreview
export const networkIdQaNet = __napiModule.exports.networkIdQaNet
export const networkIdTestNet = __napiModule.exports.networkIdTestNet
export const networkIdUndeployed = __napiModule.exports.networkIdUndeployed
export const networkIsFundClass = __napiModule.exports.networkIsFundClass
export const networkIsMainnet = __napiModule.exports.networkIsMainnet
export const networkPreset = __napiModule.exports.networkPreset
export const normalizeAmount = __napiModule.exports.normalizeAmount
export const parseAmount = __napiModule.exports.parseAmount
export const primarySegmentId = __napiModule.exports.primarySegmentId
export const protocolVersionMaxSupported = __napiModule.exports.protocolVersionMaxSupported
export const protocolVersionMinSupported = __napiModule.exports.protocolVersionMinSupported
export const revertFailedSegments = __napiModule.exports.revertFailedSegments
export const revertTransaction = __napiModule.exports.revertTransaction
export const Role = __napiModule.exports.Role
export const serializeFinalizedTransaction = __napiModule.exports.serializeFinalizedTransaction
export const signTransferRecipe = __napiModule.exports.signTransferRecipe
export const submitFinalized = __napiModule.exports.submitFinalized
export const syncProgressDefault = __napiModule.exports.syncProgressDefault
export const transactionCostModelZero = __napiModule.exports.transactionCostModelZero
export const UpdateStatus = __napiModule.exports.UpdateStatus
export const version = __napiModule.exports.version
