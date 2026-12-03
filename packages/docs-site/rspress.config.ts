import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, type RspressPlugin } from '@rspress/core';
import { RemarkCodeBlockToGlobalComponentPluginFactory } from 'rspress-plugin-devkit';

const here = path.dirname(fileURLToPath(import.meta.url));
const basePath = process.env.DOCS_BASE_PATH ?? '/';

function moonproofMermaidPlugin(): RspressPlugin {
  const remarkMermaid = new RemarkCodeBlockToGlobalComponentPluginFactory({
    components: [
      {
        lang: 'mermaid',
        componentPath: path.join(here, 'theme/components/MoonproofMermaid.tsx'),
        childrenProvider: () => [],
        propsProvider: (code: string) => ({ code }),
      },
    ],
  });
  return {
    name: 'moonproof-mermaid',
    markdown: {
      remarkPlugins: [remarkMermaid.remarkPlugin],
      globalComponents: remarkMermaid.mdxComponents,
    },
    builderConfig: remarkMermaid.builderConfig,
  };
}

export default defineConfig({
  root: path.join(here, 'docs'),
  plugins: [moonproofMermaidPlugin()],
  globalStyles: path.join(here, 'theme/theme.css'),
  title: 'Moonproof',
  description:
    'The complete native platform for Midnight: universal wallet & React UI stack, browser Web Playground IDE, MoonVM & direct ZKIR v3.2 compiler, native Halo2 proof server, circuit simulator, privacy auditor, and 9-language SDKs.',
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
        content: 'Moonproof — Complete Native Platform for Midnight',
      },
    ],
    [
      'meta',
      {
        property: 'og:description',
        content:
          'Single-binary Rust toolchain, universal Midnight wallet & React UI stack, 3-worker Web Playground IDE, MoonVM, direct ZKIR v3.2 compiler, native Halo2 prover, circuit simulator, privacy auditing, and 9-language SDKs.',
      },
    ],
    ['meta', { name: 'twitter:card', content: 'summary' }],
    [
      'meta',
      {
        name: 'twitter:title',
        content: 'Moonproof — Complete Native Platform for Midnight',
      },
    ],
    [
      'meta',
      {
        name: 'twitter:description',
        content:
          'Wallets, React UI, Web Playground, MoonVM, direct ZKIR v3.2, Halo2 prover, circuit simulator, privacy auditing, and 9-language SDKs for Midnight.',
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
      { text: 'Wallets & UI', link: '/wallet/web-and-react' },
      {
        text: 'Playground',
        items: [
          { text: 'Launch Playground ↗', link: `${basePath}playground/` },
          { text: 'Playground Guide', link: '/guides/playground' },
        ],
      },
      { text: 'Guides', link: '/guides/simulator' },
      { text: 'SDKs', link: '/sdks/overview' },
      { text: 'Reference', link: '/reference/architecture' },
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
          text: 'Wallet & dApp Stack',
          items: [
            {
              text: 'Wallet SDK, Shadow DOM UI & React',
              link: '/wallet/web-and-react',
            },
            {
              text: 'HTTP Wallet Server',
              link: '/wallet/wallet-server',
            },
            {
              text: 'Desktop/Mobile App & Extension',
              link: '/wallet/desktop-mobile-and-extension',
            },
            {
              text: 'CLI Keystore, Faucet & Networks',
              link: '/guides/wallets-and-networks',
            },
          ],
        },
        {
          text: 'Developer Platform',
          items: [
            {
              text: 'Launch Playground ↗',
              link: `${basePath}playground/`,
            },
            {
              text: 'Browser Web Playground IDE',
              link: '/guides/playground',
            },
            {
              text: 'Circuit Simulator & Invariants',
              link: '/guides/simulator',
            },
            {
              text: 'Testing, Tracing & Coverage',
              link: '/guides/testing-and-coverage',
            },
            { text: 'Privacy Auditing', link: '/guides/privacy-auditing' },
            { text: 'Circuit & DUST Profiling', link: '/guides/profiling' },
            {
              text: 'VS Code, Zed, Formatter & LSP',
              link: '/guides/editor-and-lsp',
            },
            {
              text: 'Compact Package Manager',
              link: '/guides/package-manager',
            },
            {
              text: 'Deployment & Contracts',
              link: '/guides/deployment-and-contracts',
            },
            {
              text: 'Configuration (moonproof.toml)',
              link: '/guides/configuration',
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
        'Independent community platform for the Midnight blockchain · MIT / Apache-2.0',
    },
    enableContentAnimation: true,
  },
  markdown: {
    showLineNumbers: true,
    defaultWrapCode: false,
  },
});
