import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { MoonproofProvider } from "@moonproof/react";
import App from "./App";

const rootElement = document.getElementById("root");
if (!rootElement) {
  throw new Error("Missing #root element in index.html");
}

createRoot(rootElement).render(
  <StrictMode>
    <MoonproofProvider networkId={import.meta.env.VITE_MIDNIGHT_NETWORK} theme="midnight" autoReconnect>
      <App />
    </MoonproofProvider>
  </StrictMode>,
);
