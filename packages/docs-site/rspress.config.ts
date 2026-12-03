import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from '@rspress/core';

const here = path.dirname(fileURLToPath(import.meta.url));
const basePath = process.env.DOCS_BASE_PATH ?? '/';

export default defineConfig({
  root: path.join(here, 'docs'),
  globalStyles: path.join(here, 'theme/theme.css'),
  title: 'Moonproof',
  description:
    'Native Rust developer framework for Midnight: MoonVM bytecode, direct ZKIR v3.2 compiler, Foundry simulator, privacy auditing, 5D profiling, and 9-language SDKs.',
  logo: '/logo.svg',
  logoText: 'Moonproof',
  icon: '/favicon.svg',
  base: basePath,
  outDir: 'doc_build',
  head: [
    ['meta', { name: 'theme-color', content: '#070910' }],
    ['link', { rel: 'preconnect', href: 'https://fonts.googleapis.com' }],
    [
      'link',
      {
        rel: 'preconnect',
        href: 'https://fonts.gstatic.com',
        crossorigin: '',
      },
    ],
    [
      'link',
      {
        rel: 'stylesheet',
        href: 'https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@400;500;600&family=Space+Grotesk:wght@500;600;700&display=swap',
      },
    ],
    ['meta', { property: 'og:type', content: 'website' }],
    [
      'meta',
      {
        property: 'og:title',
        content: 'Moonproof — Native Midnight Developer Framework',
      },
    ],
    [
      'meta',
      {
        property: 'og:description',
        content:
          'Single-binary Rust toolchain for Midnight: MoonVM register bytecode, direct MoonIr to ZKIR v3.2 compilation, Foundry-style invariant simulator, MP001–MP005 privacy auditing, 5D circuit/DUST profiling, and 9-language SDKs.',
      },
    ],
    ['meta', { name: 'twitter:card', content: 'summary' }],
    [
      'meta',
      {
        name: 'twitter:title',
        content: 'Moonproof — Native Midnight Developer Framework',
      },
    ],
    [
      'meta',
      {
        name: 'twitter:description',
        content:
          'Build, simulate, audit, profile, and deploy Midnight Compact contracts with one Rust binary and 9 typed language SDKs.',
      },
    ],
  ],
  themeConfig: {
    darkMode: true,
    lastUpdated: true,
    editLink: {
      docRepoBaseUrl:
        'https://github.com/salamaashoush/moonproof/tree/main/packages/docs-site/docs',
    },
    socialLinks: [
      {
        icon: 'github',
        mode: 'link',
        content: 'https://github.com/salamaashoush/moonproof',
      },
    ],
    nav: [
      { text: 'Getting Started', link: '/getting-started/overview' },
      { text: 'Guides', link: '/guides/configuration' },
      { text: 'Foundry Simulator', link: '/guides/foundry-simulator' },
      { text: 'SDKs', link: '/sdks/overview' },
      { text: 'CLI', link: '/reference/cli' },
      { text: 'Architecture', link: '/reference/architecture' },
    ],
    sidebar: {
      '/': [
        {
          text: 'Getting Started',
          items: [
            { text: 'Overview', link: '/getting-started/overview' },
            {
              text: 'Installation & Toolchain',
              link: '/getting-started/installation',
            },
            { text: '60-Second Quickstart', link: '/getting-started/quickstart' },
          ],
        },
        {
          text: 'Core Workflows',
          items: [
            {
              text: 'Configuration (moonproof.toml)',
              link: '/guides/configuration',
            },
            {
              text: 'Foundry Simulator & Invariants',
              link: '/guides/foundry-simulator',
            },
            {
              text: 'Testing, Tracing & Coverage',
              link: '/guides/testing-and-coverage',
            },
            { text: 'Privacy Auditing', link: '/guides/privacy-auditing' },
            { text: 'Circuit & DUST Profiling', link: '/guides/profiling' },
            {
              text: 'Compact Package Manager',
              link: '/guides/package-manager',
            },
            {
              text: 'Editor Setup, Formatting & LSP',
              link: '/guides/editor-and-lsp',
            },
            {
              text: 'Deployment & Contracts',
              link: '/guides/deployment-and-contracts',
            },
            {
              text: 'Wallets, Faucet & Networks',
              link: '/guides/wallets-and-networks',
            },
          ],
        },
        {
          text: 'SDKs & Languages',
          items: [
            { text: 'Multi-Language Overview', link: '/sdks/overview' },
            { text: 'Rust SDK', link: '/sdks/rust' },
            { text: 'TypeScript, Node & WASM', link: '/sdks/typescript' },
            {
              text: 'Python, Go, Kotlin, Swift, C#, Ruby',
              link: '/sdks/ffi-languages',
            },
            { text: 'Dart & Flutter SDK', link: '/sdks/dart-flutter' },
          ],
        },
        {
          text: 'Reference',
          items: [
            { text: 'CLI Reference', link: '/reference/cli' },
            { text: 'HTTP Proof Server API', link: '/reference/proof-server' },
            {
              text: 'Architecture & Conformance',
              link: '/reference/architecture',
            },
            { text: 'AI Agents & MCP', link: '/reference/ai-agents' },
          ],
        },
      ],
    },
    footer: {
      message:
        'Independent community toolkit for the Midnight blockchain · MIT / Apache-2.0',
    },
    enableContentAnimation: true,
  },
  markdown: {
    showLineNumbers: true,
    defaultWrapCode: false,
  },
});
