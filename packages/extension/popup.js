const pill = document.getElementById("status-pill");
const content = document.getElementById("content");

function shortAddr(addr) {
  return addr && addr.length > 24 ? `${addr.slice(0, 12)}…${addr.slice(-6)}` : addr || "";
}

function formatNight(rawMap) {
  const rawStr =
    rawMap?.["0".repeat(64)] ?? rawMap?.NIGHT ?? Object.values(rawMap || {})[0] ?? "0";
  try {
    const night = Number(BigInt(String(rawStr))) / 1_000_000;
    if (night >= 1_000_000) return `${(night / 1_000_000).toFixed(2)}M`;
    if (night >= 1_000) return `${(night / 1_000).toFixed(2)}K`;
    return night.toLocaleString(undefined, { maximumFractionDigits: 4 });
  } catch {
    return "0";
  }
}

function formatDust(dustObj) {
  try {
    const raw = BigInt(String(dustObj?.balance ?? "0"));
    const dust = Number(raw / 1_000_000_000_000n) / 1_000;
    if (dust >= 1_000_000_000) return `${(dust / 1_000_000_000).toFixed(2)}B`;
    if (dust >= 1_000_000) return `${(dust / 1_000_000).toFixed(2)}M`;
    if (dust >= 1_000) return `${(dust / 1_000).toFixed(2)}K`;
    return dust.toFixed(2);
  } catch {
    return "0.00";
  }
}

function render(info) {
  content.innerHTML = "";
  if (info.state === "offline") {
    pill.textContent = "Desktop Offline";
    pill.className = "pill";
    content.innerHTML = `
      <div class="muted">Moonproof Desktop is not running. Launch the native vault app to sign Midnight dApp requests with Touch ID &amp; local Rust ZK proving.</div>
      <button id="launch-btn" class="primary">Launch Moonproof Desktop</button>
      <button id="retry-btn" class="secondary">Retry Connection</button>
    `;
    document.getElementById("launch-btn").onclick = () => {
      chrome.tabs.create({ url: "moonproof://open" });
    };
    document.getElementById("retry-btn").onclick = () => load(false);
    return;
  }

  if (info.state === "locked") {
    pill.textContent = "Locked";
    pill.className = "pill pill-warn";
    content.innerHTML = `
      <div class="muted">Moonproof Desktop is running and locked. Unlock your vault to authorize Midnight dApps.</div>
      <button id="unlock-btn" class="primary">Unlock in Desktop App</button>
    `;
    document.getElementById("unlock-btn").onclick = () => {
      chrome.tabs.create({ url: "moonproof://unlock" });
    };
    return;
  }

  if (info.state === "needs-approval") {
    pill.textContent = info.health?.networkId || "Connected";
    pill.className = "pill pill-ok";
    content.innerHTML = `
      <div class="muted">Connected to Moonproof Desktop. <code>window.midnight.moonproof</code> is active on all pages. Pair this toolbar popup once to view balances &amp; addresses here.</div>
      <button id="auth-btn" class="primary">Pair Extension Popup</button>
    `;
    document.getElementById("auth-btn").onclick = () => load(true);
    return;
  }

  pill.textContent = info.health?.networkId || "Online";
  pill.className = "pill pill-ok";

  const balGrid = document.createElement("div");
  balGrid.className = "bal-grid";
  balGrid.innerHTML = `
    <div class="bal-box">
      <div class="bal-label">NIGHT</div>
      <div class="bal-val">${formatNight(info.balances?.unshielded)}</div>
    </div>
    <div class="bal-box">
      <div class="bal-label">DUST</div>
      <div class="bal-val">${formatDust(info.balances?.dust)}</div>
    </div>
  `;
  content.appendChild(balGrid);

  const rows = [
    ["NIGHT", info.addresses?.unshieldedAddress],
    ["Shielded", info.addresses?.shieldedAddress],
    ["DUST", info.addresses?.dustAddress],
  ].filter(([, addr]) => Boolean(addr));

  for (const [label, addr] of rows) {
    const row = document.createElement("div");
    row.className = "addr-row";
    row.innerHTML = `
      <div>
        <div style="font-weight:600;">${label}</div>
        <div class="mono">${shortAddr(addr)}</div>
      </div>
    `;
    const copyBtn = document.createElement("button");
    copyBtn.textContent = "Copy";
    copyBtn.onclick = () => {
      navigator.clipboard.writeText(addr);
      copyBtn.textContent = "Copied!";
      setTimeout(() => (copyBtn.textContent = "Copy"), 1200);
    };
    row.appendChild(copyBtn);
    content.appendChild(row);
  }

  const openAppBtn = document.createElement("button");
  openAppBtn.className = "secondary";
  openAppBtn.textContent = "Open Moonproof Desktop";
  openAppBtn.onclick = () => chrome.tabs.create({ url: "moonproof://open" });
  content.appendChild(openAppBtn);
}

function load(interactive = false) {
  chrome.runtime.sendMessage({ type: "MOONPROOF_POPUP_SUMMARY", interactive }, (reply) => {
    if (reply?.ok) render(reply.result);
    else render({ state: "offline" });
  });
}

load(false);
