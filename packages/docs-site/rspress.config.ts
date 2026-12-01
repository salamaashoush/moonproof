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
    'High-performance developer framework, simulator, privacy auditor, profiler, package manager, and multi-language SDK for Midnight.',
  logo: '/logo.svg',
  logoText: 'Moonproof',
  icon: '/favicon.svg',
  base: basePath,
  outDir: 'doc_build',
  themeConfig: {
    darkMode: true,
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
        'Independent community toolkit for the Midnight blockchain. MIT Licensed.',
    },
    enableContentAnimation: true,
  },
  markdown: {
    showLineNumbers: true,
    defaultWrapCode: false,
  },
});
