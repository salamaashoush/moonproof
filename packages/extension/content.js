/**
 * Moonproof Isolated Content Script.
 *
 * Ultra-thin, zero-key security boundary bridging `inpage.js` (`MAIN` world,
 * `window.midnight.moonproof`) to `background.js` (MV3 service worker), where
 * the browser verifies `sender.origin` before forwarding to Moonproof Desktop.
 */

(() => {
  const CHANNEL_REQ = "MOONPROOF_EXT_REQ_V1";
  const CHANNEL_RES = "MOONPROOF_EXT_RES_V1";

  window.addEventListener("message", (event) => {
    if (event.source !== window || !event.data || event.data.channel !== CHANNEL_REQ) return;
    const { id, method, params } = event.data;
    if (typeof chrome === "undefined" || !chrome.runtime?.sendMessage) {
      window.postMessage(
        { channel: CHANNEL_RES, id, ok: false, error: "Moonproof Extension runtime unavailable" },
        "*",
      );
      return;
    }
    chrome.runtime.sendMessage({ type: "MOONPROOF_RPC", method, params }, (reply) => {
      if (chrome.runtime.lastError) {
        window.postMessage(
          { channel: CHANNEL_RES, id, ok: false, error: chrome.runtime.lastError.message },
          "*",
        );
        return;
      }
      window.postMessage(
        {
          channel: CHANNEL_RES,
          id,
          ok: Boolean(reply?.ok),
          result: reply?.result,
          error: reply?.error,
          code: reply?.code,
          data: reply?.data,
        },
        "*",
      );
    });
  });
})();
