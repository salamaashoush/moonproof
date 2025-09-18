# Midnight Prover - Cross-Platform Proof Generation App

A Tauri-based application for generating zero-knowledge proofs for the Midnight blockchain. This app can run on desktop (Windows, macOS, Linux), mobile (iOS, Android), and as a web service.

## Features

- 🖥️ **Cross-platform**: Desktop and mobile support via Tauri
- 🔐 **Zero-knowledge proof generation** using Midnight's zkir system
- 💾 **Multiple proving modes**: Standard, Incremental (low memory), Parallel (fast)
- 📊 **Performance metrics**: Track proving time and memory usage
- 🔑 **Key management**: Load and cache proving keys efficiently
- 📱 **Mobile optimized**: Low memory mode for mobile devices

## Architecture

```
midnight-prover/
├── src-tauri/              # Rust backend
│   ├── src/
│   │   ├── lib.rs          # Tauri commands and app setup
│   │   └── proof_engine.rs # Core proving logic
│   └── Cargo.toml          # Links to Midnight crates
├── src/                    # TypeScript frontend
│   ├── main.ts             # UI logic
│   └── styles.css          # Styling
└── index.html              # Main UI
```

## Prerequisites

- Rust toolchain
- Node.js and npm
- Tauri CLI: `npm install -g @tauri-apps/cli`
- For mobile: Android Studio / Xcode

## Installation

```bash
# Clone and enter directory
cd /home/salama/Workspace/midnight/midnight-prover

# Install dependencies
npm install

# Build the Midnight ledger (required for linked crates)
cd ../midnight-ledger
cargo build
```

## Development

### Desktop Development

```bash
# Run in development mode
npm run tauri dev

# Build for production
npm run tauri build
```

### Mobile Setup

#### Android

```bash
# Initialize Android support
npm run tauri android init

# Run on Android device/emulator
npm run tauri android dev

# Build Android APK
npm run tauri android build
```

#### iOS

```bash
# Initialize iOS support
npm run tauri ios init

# Run on iOS device/simulator
npm run tauri ios dev

# Build iOS app
npm run tauri ios build
```

## Usage

1. **Select Network**: Choose between Mainnet, Testnet, or Local Development
2. **Input Transaction**: Paste unsigned transaction data (hex or base64)
3. **Choose Proving Mode**:
   - **Standard**: Default mode with full optimizations
   - **Incremental**: Low memory mode for mobile devices
   - **Parallel**: Fast mode using multiple CPU cores
4. **Generate Proof**: Click to start proof generation
5. **View Results**: See metrics and copy the proven transaction

## Integration with Midnight Ledger

This app directly uses the following Midnight crates:
- `midnight-ledger`: Transaction structures and validation
- `midnight-zkir`: Zero-knowledge IR and proof generation
- `midnight-transient-crypto`: Cryptographic operations
- `midnight-base-crypto`: Core cryptographic primitives
- `midnight-zswap`: Shielded swap protocol

## Platform-Specific Optimizations

### Desktop
- Full parallelization of proof generation
- 200MB key cache
- Preload proving keys in background

### Mobile
- Low memory mode with incremental proving
- 50MB key cache
- Single proof at a time to conserve resources

### Web (future)
- WebAssembly compilation for browser execution
- Web Workers for parallel proving
- IndexedDB for key caching

## API Endpoints (HTTP Server Mode)

The app can also run as an HTTP server:

```rust
// Future implementation
POST /prove
{
  "transaction": "hex_or_base64",
  "network_id": "testnet",
  "platform_hints": {
    "low_memory": false,
    "max_parallel": 4
  }
}
```

## Testing

```bash
# Run tests
cargo test --manifest-path src-tauri/Cargo.toml

# Run with mock proving (faster)
cargo test --manifest-path src-tauri/Cargo.toml --features mock-verify
```

## Building for Production

### Desktop Builds

```bash
# Windows
npm run tauri build -- --target x86_64-pc-windows-msvc

# macOS (Intel)
npm run tauri build -- --target x86_64-apple-darwin

# macOS (Apple Silicon)
npm run tauri build -- --target aarch64-apple-darwin

# Linux
npm run tauri build -- --target x86_64-unknown-linux-gnu
```

### Mobile Builds

```bash
# Android APK
npm run tauri android build -- --apk

# iOS IPA
npm run tauri ios build
```

## Key Distribution

Proving keys can be distributed via:
1. **Embedded**: Include in app bundle (increases size)
2. **Download**: Fetch from CDN on first use
3. **Hybrid**: Small keys embedded, large keys downloaded

## Security Considerations

- Never expose secret keys in logs
- Validate all transaction inputs
- Use secure random number generation
- Implement rate limiting for server mode

## Contributing

1. Follow Rust and TypeScript best practices
2. Add tests for new functionality
3. Update documentation
4. Ensure cross-platform compatibility

## License

Apache-2.0 (matching Midnight Ledger)

## Support

For issues or questions, refer to the Midnight documentation or open an issue in this repository.