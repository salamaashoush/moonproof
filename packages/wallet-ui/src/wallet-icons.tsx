import type { JSXElement } from "@barqjs/core";

let nextGradientId = 0;

/**
 * Crisp 36x36 squircle brand icons for Midnight ecosystem wallets.
 */
export function WalletBrandIcon(props: { readonly id: string; readonly size?: number }): JSXElement {
  const size = props.size ?? 36;
  const key = props.id.toLowerCase();
  const uid = ++nextGradientId;

  if (key.includes("lace")) {
    const gradId = `mp-lace-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <path d="M11 11.5h4.2v10.2h9.8V25.5H11v-14Z" fill="#fff" />
        <circle cx="23.5" cy="13.5" r="2.6" fill="#fda4af" />
        <defs>
          <linearGradient id={gradId} x1="2" y1="2" x2="34" y2="34" gradientUnits="userSpaceOnUse">
            <stop stop-color="#f43f5e" />
            <stop offset="1" stop-color="#7c3aed" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key === "1am" || key.includes("oneam")) {
    const gradId = `mp-1am-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <path d="M13 13l4-2.5V25h-3.2V14.8l-2 .9V13Z" fill="#fff" />
        <path d="M20 25l3.5-11h2.7L22.7 25H20Z" fill="#a5f3fc" />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#0f172a" />
            <stop offset="1" stop-color="#0e7490" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key.includes("gero")) {
    const gradId = `mp-gero-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <path
          d="M24.2 14.5a7.2 7.2 0 1 0 .6 6.8H18v-3.2h9.2v2.4a9.6 9.6 0 1 1-2.2-8.2l-2.3 2.2Z"
          fill="#fff"
        />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#f97316" />
            <stop offset="1" stop-color="#db2777" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key.includes("eternl")) {
    const gradId = `mp-eternl-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <path
          d="M11 12h14v3H14.5v1.8h8.5v2.8h-8.5v1.9H25v3H11V12Z"
          fill="#fff"
        />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#10b981" />
            <stop offset="1" stop-color="#0284c7" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key.includes("nufi")) {
    const gradId = `mp-nufi-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <path d="M11.5 24.5v-13h3.2l6.6 8v-8h3.2v13h-3.2l-6.6-8v8h-3.2Z" fill="#fff" />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#2563eb" />
            <stop offset="1" stop-color="#1e40af" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key.includes("ctrl") || key.includes("xdefi")) {
    const gradId = `mp-ctrl-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <path
          d="M23.5 14.3a6.5 6.5 0 1 0 0 7.4l2.4 1.9a9.5 9.5 0 1 1 0-11.2l-2.4 1.9Z"
          fill="#fff"
        />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#18181b" />
            <stop offset="1" stop-color="#52525b" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key.includes("mobile") || key.includes("universal") || key.includes("qr")) {
    const gradId = `mp-mob-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <rect x="9.5" y="9.5" width="6.5" height="6.5" rx="1.5" stroke="#fff" stroke-width="2" />
        <rect x="20" y="9.5" width="6.5" height="6.5" rx="1.5" stroke="#fff" stroke-width="2" />
        <rect x="9.5" y="20" width="6.5" height="6.5" rx="1.5" stroke="#fff" stroke-width="2" />
        <rect x="20" y="20" width="2.8" height="2.8" rx="0.6" fill="#c4b5fd" />
        <rect x="24" y="24" width="2.8" height="2.8" rx="0.6" fill="#fff" />
        <rect x="24" y="20" width="2.8" height="2.8" rx="0.6" fill="#fff" />
        <rect x="20" y="24" width="2.8" height="2.8" rx="0.6" fill="#fff" />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#6366f1" />
            <stop offset="1" stop-color="#4338ca" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key.includes("desktop") || key.includes("loopback")) {
    const gradId = `mp-desk-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <rect x="8.5" y="10" width="19" height="12.5" rx="2.5" stroke="#fff" stroke-width="2" />
        <path d="M14 26h8M18 22.5V26" stroke="#c7d2fe" stroke-width="2" stroke-linecap="round" />
        <path d="M15.5 13.5a4 4 0 1 0 5 5 3.4 3.4 0 0 1-5-5Z" fill="#fff" />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#4f46e5" />
            <stop offset="1" stop-color="#1e1b4b" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  if (key.includes("moonproof") || key.includes("playground") || key.includes("in-app")) {
    const gradId = `mp-wallet-grad-${uid}`;
    return (
      <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
        <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
        <path
          d="M14.2 11.2a8.2 8.2 0 1 0 10.6 10.6 6.8 6.8 0 0 1-10.6-10.6Z"
          fill="#fff"
        />
        <circle cx="24" cy="12.5" r="1.6" fill="#c4b5fd" />
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
            <stop stop-color="#6366f1" />
            <stop offset="1" stop-color="#9333ea" />
          </linearGradient>
        </defs>
      </svg>
    );
  }

  return (
    <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
      <rect width="36" height="36" rx="10" fill="#27272a" />
      <rect x="9.5" y="11.5" width="17" height="13" rx="3" stroke="#fff" stroke-width="2" />
      <circle cx="22" cy="18" r="1.5" fill="#fff" />
    </svg>
  );
}
