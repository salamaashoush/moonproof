import {
  ConnectedWallet,
  connect,
  genesisMintWalletSeedHex,
  load,
  networkPreset,
  simulator,
  type Artifact,
  type Chain,
  type Contract,
} from "@moonproof/node";
import type { BboardShape, State } from "./contracts/bboard";
import { connectBrowserWallet } from "./wallet";

interface BboardPrivateState {
  secretKey: Uint8Array;
}

type ConnectionMode = "simulator" | "wallet" | "localdev";

const SECRET_STORAGE_KEY = "moonproof:bboard:secret-key";

const els = {
  statusBadge: document.getElementById("status-badge") as HTMLSpanElement,
  modeSelect: document.getElementById("mode-select") as HTMLSelectElement,
  connectBtn: document.getElementById("connect-btn") as HTMLButtonElement,
  networkConfig: document.getElementById("network-config") as HTMLDivElement,
  proofServerInput: document.getElementById("proof-server-input") as HTMLInputElement,
  indexerInput: document.getElementById("indexer-input") as HTMLInputElement,
  walletInfo: document.getElementById("wallet-info") as HTMLDivElement,
  deployBtn: document.getElementById("deploy-btn") as HTMLButtonElement,
  joinAddress: document.getElementById("join-address") as HTMLInputElement,
  joinBtn: document.getElementById("join-btn") as HTMLButtonElement,
  contractInfo: document.getElementById("contract-info") as HTMLDivElement,
  boardStateLabel: document.getElementById("board-state-label") as HTMLDivElement,
  boardMessage: document.getElementById("board-message") as HTMLDivElement,
  boardSequence: document.getElementById("board-sequence") as HTMLElement,
  boardOwner: document.getElementById("board-owner") as HTMLSpanElement,
  messageInput: document.getElementById("message-input") as HTMLInputElement,
  postBtn: document.getElementById("post-btn") as HTMLButtonElement,
  takedownBtn: document.getElementById("takedown-btn") as HTMLButtonElement,
  refreshBtn: document.getElementById("refresh-btn") as HTMLButtonElement,
  log: document.getElementById("log") as HTMLPreElement,
};

let artifact: Artifact<BboardShape> | null = null;
let chain: Chain | null = null;
let board: Contract<BboardShape, BboardPrivateState> | null = null;
let busy = false;

function log(line: string): void {
  const ts = new Date().toLocaleTimeString();
  els.log.textContent += `[${ts}] ${line}\n`;
  els.log.scrollTop = els.log.scrollHeight;
}

function toHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

function fromHex(hex: string): Uint8Array {
  const clean = hex.replace(/^0x/, "");
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    out[i] = parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function loadOrCreateSecretKey(): Uint8Array {
  const saved = window.localStorage.getItem(SECRET_STORAGE_KEY);
  if (saved && /^[0-9a-fA-F]{64}$/.test(saved)) {
    return fromHex(saved);
  }
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  window.localStorage.setItem(SECRET_STORAGE_KEY, toHex(bytes));
  return bytes;
}

const witnesses = {
  localSecretKey: (ps: BboardPrivateState) => ({
    observed: ps.secretKey,
    next: ps,
  }),
};

function syncButtons(): void {
  const hasChain = chain !== null;
  const hasBoard = board !== null;
  els.connectBtn.disabled = busy;
  els.deployBtn.disabled = busy || !hasChain;
  els.joinBtn.disabled = busy || !hasChain;
  els.messageInput.disabled = busy || !hasBoard;
  els.postBtn.disabled = busy || !hasBoard;
  els.takedownBtn.disabled = busy || !hasBoard;
  els.refreshBtn.disabled = busy || !hasBoard;
}

async function withBusy(label: string, fn: () => Promise<void>): Promise<void> {
  busy = true;
  syncButtons();
  try {
    await fn();
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    log(`ERROR (${label}): ${msg}`);
  } finally {
    busy = false;
    syncButtons();
  }
}

async function ensureArtifact(): Promise<Artifact<BboardShape>> {
  if (!artifact) {
    log("Loading /bboard artifact (IR + verifier keys)...");
    artifact = await load<BboardShape>("/bboard");
    log(`Loaded artifact '${artifact.name}' (circuits: ${artifact.circuits.join(", ")})`);
  }
  return artifact;
}

async function refreshBoard(): Promise<void> {
  if (!board) return;
  const state: State = await board.ledger.state();
  const message = await board.ledger.message();
  const sequence = await board.ledger.sequence();
  const owner = await board.ledger.owner();

  els.boardStateLabel.textContent = `STATE: ${state}`;
  els.boardSequence.textContent = sequence.toString();
  els.boardOwner.textContent = toHex(owner).slice(0, 24) + "…";

  if (state === "OCCUPIED" && message.is_some) {
    els.boardMessage.textContent = message.value;
    els.boardMessage.classList.remove("board-empty");
  } else {
    els.boardMessage.textContent = "Board is vacant — post a message below.";
    els.boardMessage.classList.add("board-empty");
  }
}

els.modeSelect.addEventListener("change", () => {
  const mode = els.modeSelect.value as ConnectionMode;
  els.networkConfig.classList.toggle("hidden", mode === "simulator");
});

els.connectBtn.addEventListener("click", () => {
  void withBusy("connect", async () => {
    const mode = els.modeSelect.value as ConnectionMode;
    board = null;
    els.contractInfo.textContent = "";
    els.joinAddress.value = "";
    els.boardStateLabel.textContent = "STATE: —";
    els.boardMessage.textContent = "No board connected yet.";
    els.boardMessage.classList.add("board-empty");
    els.boardSequence.textContent = "—";
    els.boardOwner.textContent = "—";

    await ensureArtifact();

    if (mode === "simulator") {
      chain = simulator();
      const alice = chain.account("alice");
      els.statusBadge.textContent = "Simulator";
      els.statusBadge.classList.add("connected");
      els.walletInfo.innerHTML = `<div>Mode: <strong>in-page simulator</strong></div><div>Signer: <span class="mono">${alice.name}</span></div>`;
      log("Connected to in-page simulator.");
      return;
    }

    const proofServerUrl = els.proofServerInput.value.trim();
    const indexerUrl = els.indexerInput.value.trim();

    if (mode === "wallet") {
      log("Connecting to Moonproof Wallet...");
      const { label, connector } = await connectBrowserWallet("undeployed");
      chain = await connect(connector, {
        proofServerUrl: proofServerUrl || undefined,
        indexerUrl: indexerUrl || undefined,
        privateState: "localStorage",
      });
      const acct = chain.account("wallet");
      els.statusBadge.textContent = `${label} (${chain.kind})`;
      els.statusBadge.classList.add("connected");
      els.walletInfo.innerHTML = `<div>Wallet: <strong>${label}</strong></div><div>Address: <span class="mono">${acct.address}</span></div>`;
      log(`Connected via ${label} on network '${chain.kind}'.`);
      return;
    }

    const preset = networkPreset("localdev");
    if (!preset) throw new Error("Built-in localdev preset is unavailable");
    log(`Opening localdev genesis wallet (${preset.nodeWs})...`);
    const wallet = await ConnectedWallet.open({
      network: preset,
      seedHex: genesisMintWalletSeedHex(),
      proofServerUrl,
    });
    chain = await connect(wallet, {
      proofServerUrl,
      indexerUrl: indexerUrl || undefined,
      privateState: "localStorage",
    });
    const addr = wallet.getUnshieldedAddress();
    const dust = await wallet.getDustBalance();
    els.statusBadge.textContent = `Localdev (${chain.kind})`;
    els.statusBadge.classList.add("connected");
    els.walletInfo.innerHTML = `<div>Address: <span class="mono">${addr}</span></div><div>Dust: <span class="mono">${dust.balance}</span></div>`;
    log(`Connected to localdev genesis wallet (${addr.slice(0, 26)}…).`);
  });
});

els.deployBtn.addEventListener("click", () => {
  void withBusy("deploy", async () => {
    if (!chain) return;
    const art = await ensureArtifact();
    const secretKey = loadOrCreateSecretKey();
    log(`Deploying '${art.name}' on ${chain.kind}...`);
    const t0 = performance.now();
    board = await chain.deploy(art, {
      witnesses,
      privateState: { secretKey },
    });
    const elapsed = Math.round(performance.now() - t0);
    els.joinAddress.value = board.address;
    els.contractInfo.innerHTML = `<div>Contract: <span class="mono">${board.address}</span></div>`;
    log(`Deployed bboard at ${board.address} (${elapsed}ms).`);
    await refreshBoard();
  });
});

els.joinBtn.addEventListener("click", () => {
  void withBusy("join", async () => {
    if (!chain) return;
    const addr = els.joinAddress.value.trim();
    if (!addr) throw new Error("Enter a deployed contract address first");
    const art = await ensureArtifact();
    const secretKey = loadOrCreateSecretKey();
    log(`Joining bboard at ${addr}...`);
    board = await chain.join(art, addr, {
      witnesses,
      privateState: { secretKey },
    });
    els.contractInfo.innerHTML = `<div>Contract: <span class="mono">${board.address}</span></div>`;
    log(`Joined bboard at ${board.address}.`);
    await refreshBoard();
  });
});

els.postBtn.addEventListener("click", () => {
  void withBusy("post", async () => {
    if (!board) return;
    const text = els.messageInput.value.trim();
    if (!text) throw new Error("Message cannot be empty");
    log(`Calling post("${text}")...`);
    const t0 = performance.now();
    const receipt = await board.tx.post(text);
    const elapsed = Math.round(performance.now() - t0);
    const where = receipt.txHash ? ` tx=${receipt.txHash.slice(0, 16)}… block=${receipt.blockHeight}` : "";
    log(`Posted message (${elapsed}ms).${where}`);
    els.messageInput.value = "";
    await refreshBoard();
  });
});

els.takedownBtn.addEventListener("click", () => {
  void withBusy("takeDown", async () => {
    if (!board) return;
    log("Calling takeDown()...");
    const t0 = performance.now();
    const receipt = await board.tx.takeDown();
    const elapsed = Math.round(performance.now() - t0);
    const where = receipt.txHash ? ` tx=${receipt.txHash.slice(0, 16)}… block=${receipt.blockHeight}` : "";
    log(`Took down message: "${receipt.result}" (${elapsed}ms).${where}`);
    await refreshBoard();
  });
});

els.refreshBtn.addEventListener("click", () => {
  void withBusy("refresh", async () => {
    await refreshBoard();
    log("Refreshed ledger state.");
  });
});

syncButtons();
log("Ready. Choose a mode and click Connect.");
