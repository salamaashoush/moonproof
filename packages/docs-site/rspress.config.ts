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
    'High-performance Rust developer framework, simulator, privacy auditor, profiler, package manager, and 9-language SDK for Midnight.',
  logo: '/logo.svg',
  logoText: 'Moonproof',
  icon: '/favicon.svg',
  base: basePath,
  outDir: 'doc_build',
  head: [
    ['meta', { name: 'theme-color', content: '#070910' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:title', content: 'Moonproof — Native Midnight Developer Framework' }],
    [
      'meta',
      {
        property: 'og:description',
        content:
          'Single-binary Rust toolchain for Midnight: millisecond in-process simulator, deep IR coverage, MP001–MP005 privacy auditing, 5D circuit/DUST profiling, Node-free package manager, and 9-language SDKs.',
      },
    ],
    ['meta', { name: 'twitter:card', content: 'summary' }],
    ['meta', { name: 'twitter:title', content: 'Moonproof — Native Midnight Developer Framework' }],
  ],
  themeConfig: {
    darkMode: true,
    lastUpdated: true,
    editLink: {
      docRepoBaseUrl:
        'https://github.com/salamaashoush/moonproof/tree/main/packages/docs-site/docs',
      text: 'Edit this page on GitHub',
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
      { text: 'SDKs', link: '/sdks/overview' },
      { text: 'CLI Reference', link: '/reference/cli' },
      { text: 'AI & MCP', link: '/reference/ai-agents' },
      { text: 'Architecture', link: '/reference/architecture' },
    ],
    sidebar: {
      '/': [
        {
          text: 'Getting Started',
          items: [
            { text: 'Overview', link: '/getting-started/overview' },
            { text: 'Installation & Toolchain', link: '/getting-started/installation' },
            { text: '60-Second Quickstart', link: '/getting-started/quickstart' },
          ],
        },
        {
          text: 'Core Workflows',
          items: [
            { text: 'Configuration (moonproof.toml)', link: '/guides/configuration' },
            { text: 'Testing, Tracing & Coverage', link: '/guides/testing-and-coverage' },
            { text: 'Privacy Auditing', link: '/guides/privacy-auditing' },
            { text: 'Circuit & DUST Profiling', link: '/guides/profiling' },
            { text: 'Compact Package Manager', link: '/guides/package-manager' },
            { text: 'Editor Setup, Formatting & LSP', link: '/guides/editor-and-lsp' },
            { text: 'Deployment & Contracts', link: '/guides/deployment-and-contracts' },
            { text: 'Wallets, Faucet & Networks', link: '/guides/wallets-and-networks' },
          ],
        },
        {
          text: 'SDKs & Languages',
          items: [
            { text: 'Multi-Language Overview', link: '/sdks/overview' },
            { text: 'Rust SDK', link: '/sdks/rust' },
            { text: 'TypeScript, Node & WASM', link: '/sdks/typescript' },
            { text: 'Python, Go, Kotlin, Swift, C#, Ruby', link: '/sdks/ffi-languages' },
          ],
        },
        {
          text: 'Reference',
          items: [
            { text: 'CLI Reference', link: '/reference/cli' },
            { text: 'HTTP Proof Server API', link: '/reference/proof-server' },
            { text: 'Architecture & Conformance', link: '/reference/architecture' },
            { text: 'AI Agents, MCP & Evals', link: '/reference/ai-agents' },
          ],
        },
      ],
    },
    footer: {
      message:
        'Independent community toolkit for the Midnight blockchain · Dual-licensed MIT OR Apache-2.0.',
    },
    enableContentAnimation: true,
  },
  markdown: {
    showLineNumbers: true,
    defaultWrapCode: false,
  },
});
