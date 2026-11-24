/**
 * App-aware proving provider that auto-launches the Moonproof desktop/mobile app.
 *
 * When the app isn't running, this provider opens it via the `moonproof://` custom
 * URL scheme (deep link), then retries the HTTP connection with backoff until the
 * app's embedded proof server is ready.
 *
 * @example
 * ```ts
 * import { appProvingProvider, appProofProvider } from "@moonproof/sdk";
 *
 * // Auto-launches the Moonproof app if not running
 * const provingProvider = appProvingProvider(zkConfigProvider);
 * const proof = await provingProvider.prove(preimage, "my-circuit");
 * ```
 */

import { HttpProofProvider } from "./http-provider.js";
import { createProofProvider } from "./proof-provider.js";
import type { ProvingKeyMaterial } from "@midnightntwrk/midnight-js-protocol/v9";
import type {
  KeyMaterialSource,
  ProvingProvider,
  ProvingProviderConfig,
  ProofProvider,
} from "./types.js";

const DEFAULT_APP_URL = "http://localhost:6300";
const APP_LAUNCH_TIMEOUT = 30_000; // 30s max to wait for app to start
const APP_POLL_INTERVAL = 500; // Poll every 500ms
const MOONPROOF_SCHEME = "moonproof://";

export interface AppProviderOptions extends ProvingProviderConfig {
  /** ZK config provider for resolving circuit proving keys. */
  zkConfigProvider?: KeyMaterialSource;
  /** URL of the app's embedded proof server. Defaults to http://localhost:6300. */
  appUrl?: string;
  /** Custom URL scheme for launching the app. Defaults to moonproof://. */
  scheme?: string;
  /** Maximum time (ms) to wait for the app to launch. Defaults to 30000. */
  launchTimeout?: number;
}

/**
 * Proving provider that auto-launches the Moonproof app when it's not running.
 *
 * On first request (or when the app is detected as down), it:
 * 1. Tries to reach the app's health endpoint
 * 2. If unreachable, opens `moonproof://` deep link to launch the app
 * 3. Polls the health endpoint until the app is ready (up to 30s)
 * 4. Delegates the actual proving to {@link HttpProofProvider}
 */
export class AppProofProvider implements ProvingProvider {
  private readonly inner: HttpProofProvider;
  private readonly appUrl: string;
  private readonly scheme: string;
  private readonly launchTimeout: number;
  private appVerified = false;

  constructor(options: AppProviderOptions = {}) {
    this.appUrl = options.appUrl ?? DEFAULT_APP_URL;
    this.scheme = options.scheme ?? MOONPROOF_SCHEME;
    this.launchTimeout = options.launchTimeout ?? APP_LAUNCH_TIMEOUT;
    this.inner = new HttpProofProvider(this.appUrl, {
      timeout: options.timeout,
      zkConfigProvider: options.zkConfigProvider,
    });
  }

  async check(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    timeoutMs?: number,
  ): Promise<(bigint | undefined)[]> {
    await this.ensureAppRunning();
    return this.inner.check(serializedPreimage, keyLocation, timeoutMs);
  }

  async prove(
    serializedPreimage: Uint8Array,
    keyLocation: string,
    overwriteBindingInput?: bigint,
    timeoutMs?: number,
  ): Promise<Uint8Array> {
    await this.ensureAppRunning();
    return this.inner.prove(serializedPreimage, keyLocation, overwriteBindingInput, timeoutMs);
  }

  lookupKey(keyLocation: string): Promise<ProvingKeyMaterial | undefined> {
    return this.inner.lookupKey(keyLocation);
  }

  /**
   * Check if the Moonproof app is currently running and reachable.
   */
  async isAppRunning(): Promise<boolean> {
    try {
      const res = await fetch(`${this.appUrl}/health`, {
        signal: AbortSignal.timeout(2000),
      });
      return res.ok;
    } catch {
      return false;
    }
  }

  /**
   * Ensure the app is running, launching it via deep link if necessary.
   */
  private async ensureAppRunning(): Promise<void> {
    // Skip check if we've already verified the app is running this session
    if (this.appVerified) {
      return;
    }

    if (await this.isAppRunning()) {
      this.appVerified = true;
      return;
    }

    // App not running — try to launch it
    await this.launchApp();
    await this.waitForApp();
    this.appVerified = true;
  }

  /**
   * Launch the Moonproof app via custom URL scheme.
   *
   * On desktop (Node.js), uses `child_process.exec` to open the URL.
   * In browser contexts, uses `window.open`.
   */
  private async launchApp(): Promise<void> {
    const url = `${this.scheme}launch`;

    if (typeof window !== "undefined") {
      // Browser / React Native / mobile webview
      window.location.href = url;
    } else if (typeof globalThis !== "undefined") {
      // Node.js — use platform-specific open command
      try {
        const { exec } = await import("node:child_process");
        const { platform } = await import("node:os");
        const os = platform();

        const cmd =
          os === "darwin"
            ? `open "${url}"`
            : os === "win32"
              ? `start "" "${url}"`
              : `xdg-open "${url}"`;

        await new Promise<void>((resolve, reject) => {
          exec(cmd, (error) => {
            if (error) {
              // Deep link may fail if app isn't installed — that's OK,
              // we'll still poll and the timeout will catch it
              console.warn(`Failed to launch Moonproof app: ${error.message}`);
            }
            resolve();
          });
        });
      } catch {
        console.warn("Could not launch Moonproof app — manual start required");
      }
    }
  }

  /**
   * Poll the app's health endpoint until it responds or timeout.
   */
  private async waitForApp(): Promise<void> {
    const deadline = Date.now() + this.launchTimeout;

    while (Date.now() < deadline) {
      if (await this.isAppRunning()) {
        return;
      }
      await sleep(APP_POLL_INTERVAL);
    }

    throw new Error(
      `Moonproof app did not start within ${this.launchTimeout}ms. ` +
      `Please start the app manually or install it from https://moonproof.dev`,
    );
  }
}

// =============================================================================
// Factory functions
// =============================================================================

/**
 * Create a circuit-level proving provider that auto-launches the Moonproof app.
 *
 * @example
 * ```ts
 * import { appProvingProvider } from "@moonproof/sdk";
 *
 * const provider = appProvingProvider(zkConfigProvider);
 * const proof = await provider.prove(preimage, keyLocation);
 * ```
 */
export function appProvingProvider(
  zkConfigProvider?: KeyMaterialSource,
  config?: Omit<AppProviderOptions, "zkConfigProvider">,
): ProvingProvider {
  return new AppProofProvider({ ...config, zkConfigProvider });
}

/**
 * Create a transaction-level proof provider that auto-launches the Moonproof app.
 *
 * @example
 * ```ts
 * import { appProofProvider } from "@moonproof/sdk";
 *
 * const provider = appProofProvider(zkConfigProvider);
 * const provenTx = await provider.proveTx(unprovenTx);
 * ```
 */
export function appProofProvider(
  zkConfigProvider?: KeyMaterialSource,
  config?: Omit<AppProviderOptions, "zkConfigProvider">,
): ProofProvider {
  const provingProvider = appProvingProvider(zkConfigProvider, config);
  return createProofProvider(provingProvider);
}

// =============================================================================
// Helpers
// =============================================================================

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
