import * as monaco from "monaco-editor";

let registered = false;

/**
 * Registers the Midnight Compact language (`compact`) and TOML (`toml`) with
 * Monaco using token classes aligned with `@barqjs/arc-monaco`'s theme palettes
 * (`keyword`, `macro`, `type`, `function`, `function.defaultLibrary`, `method`,
 * `property`, `constant`, `number`, `string`, `comment`, `comment.doc`,
 * `operator`, `delimiter`).
 */
export function registerCompactLanguages(): void {
  if (registered) return;
  registered = true;

  monaco.languages.register({
    id: "compact",
    extensions: [".compact"],
    aliases: ["Compact", "compact", "Midnight Compact"],
  });

  monaco.languages.setLanguageConfiguration("compact", {
    comments: {
      lineComment: "//",
      blockComment: ["/*", "*/"],
    },
    brackets: [
      ["{", "}"],
      ["[", "]"],
      ["(", ")"],
      ["<", ">"],
    ],
    autoClosingPairs: [
      { open: "{", close: "}" },
      { open: "[", close: "]" },
      { open: "(", close: ")" },
      { open: '"', close: '"', notIn: ["string", "comment"] },
      { open: "'", close: "'", notIn: ["string", "comment"] },
    ],
    surroundingPairs: [
      { open: "{", close: "}" },
      { open: "[", close: "]" },
      { open: "(", close: ")" },
      { open: '"', close: '"' },
      { open: "<", close: ">" },
    ],
    indentationRules: {
      increaseIndentPattern: /^.*\{[^}"']*$/,
      decreaseIndentPattern: /^\s*\}/,
    },
    wordPattern: /(-?\d*\.\d\w*)|([^\s`~!@#%^&*()\-=+[{\]}\\|;:'",.<>/?]+)/g,
  });

  monaco.languages.setMonarchTokensProvider("compact", {
    defaultToken: "",
    tokenPostfix: ".compact",
    keywords: [
      "pragma",
      "language_version",
      "import",
      "include",
      "prefix",
      "export",
      "module",
      "ledger",
      "circuit",
      "pure",
      "sealed",
      "witness",
      "constructor",
      "contract",
      "struct",
      "enum",
      "new",
      "const",
      "let",
      "return",
      "if",
      "else",
      "for",
      "of",
      "to",
      "in",
      "as",
      "map",
      "fold",
      "slice",
    ],
    macros: ["disclose", "assert", "pad", "default"],
    constants: ["true", "false"],
    typeKeywords: [
      "Boolean",
      "Field",
      "Uint",
      "Bytes",
      "Vector",
      "Opaque",
      "Void",
      "Counter",
      "Cell",
      "Map",
      "Set",
      "List",
      "MerkleTree",
      "HistoricMerkleTree",
      "MerkleTreePath",
      "MerkleTreeDigest",
      "ContractAddress",
      "ZswapCoinPublicKey",
      "ShieldedCoinInfo",
      "QualifiedShieldedCoinInfo",
      "ShieldedSendResult",
      "CoinInfo",
      "Either",
      "Maybe",
      "CurvePoint",
      "JubjubPoint",
      "CompactStandardLibrary",
    ],
    builtins: [
      "persistentHash",
      "persistentCommit",
      "transientHash",
      "transientCommit",
      "degradeToTransient",
      "upgradeFromTransient",
      "ecAdd",
      "ecMul",
      "ecMulGenerator",
      "hashToCurve",
      "ownPublicKey",
      "createZswapInput",
      "createZswapOutput",
      "mintShieldedToken",
      "receiveShielded",
      "sendShielded",
      "sendImmediateShielded",
      "mergeCoin",
      "mergeCoinImmediate",
      "burnAddress",
      "tokenType",
      "blockTimeLt",
      "blockTimeLte",
      "blockTimeGt",
      "blockTimeGte",
      "merkleTreePathRoot",
      "left",
      "right",
      "some",
      "none",
      "kernel",
    ],
    operators: [
      "=",
      ">",
      "<",
      "!",
      "~",
      "?",
      ":",
      "==",
      "<=",
      ">=",
      "!=",
      "&&",
      "||",
      "++",
      "--",
      "+",
      "-",
      "*",
      "/",
      "&",
      "|",
      "^",
      "%",
      "+=",
      "-=",
      "=>",
      "..",
    ],
    symbols: /[=><!~?:&|+\-*/^%]+/,
    tokenizer: {
      root: [
        { include: "@whitespace" },

        // Member access: `round.increment(1)` or `path.leaf`
        [/(\.)([a-zA-Z_][\w$]*)(?=\s*(?:<[^>]*>)?\s*\()/, ["delimiter", "method"]],
        [/(\.)([a-zA-Z_][\w$]*)/, ["delimiter", "property"]],

        // Ledger field declaration: `ledger round: Counter`
        [/(ledger)(\s+)([a-zA-Z_][\w$]*)/, ["keyword", "white", "property"]],

        // Circuit / witness declarations: `circuit increment(`
        [/(circuit|witness)(\s+)([a-zA-Z_][\w$]*)/, ["keyword", "white", "function.declaration"]],

        // Function / builtin / macro call
        [
          /[a-zA-Z_][\w$]*(?=\s*(?:<[^>]*>)?\s*\()/,
          {
            cases: {
              "@macros": "macro",
              "@builtins": "function.defaultLibrary",
              "@keywords": "keyword",
              "@default": "function",
            },
          },
        ],

        // Identifiers, keywords, types, constants
        [
          /[a-zA-Z_][\w$]*/,
          {
            cases: {
              "@macros": "macro",
              "@keywords": "keyword",
              "@constants": "constant",
              "@typeKeywords": "type",
              "@builtins": "function.defaultLibrary",
              "@default": "variable",
            },
          },
        ],

        // PascalCase user-defined structs/enums
        [/\b[A-Z][a-zA-Z0-9_]*\b/, "type"],

        [/[{}()[\]]/, "@brackets"],
        [/[<>](?!@symbols)/, "@brackets"],
        [/@symbols/, { cases: { "@operators": "operator", "@default": "" } }],
        [/0[xX][0-9a-fA-F_]+/, "number.hex"],
        [/\d[\d_]*/, "number"],
        [/[;,:]/, "delimiter"],
        [/"([^"\\]|\\.)*$/, "string.invalid"],
        [/"/, { token: "string", bracket: "@open", next: "@string" }],
      ],
      string: [
        [/[^\\"]+/, "string"],
        [/\\./, "string.escape"],
        [/"/, { token: "string", bracket: "@close", next: "@pop" }],
      ],
      whitespace: [
        [/[ \t\r\n]+/, "white"],
        [/\/\*\*(?!\/)/, "comment.doc", "@doccomment"],
        [/\/\*/, "comment", "@comment"],
        [/\/\/\/.*$/, "comment.doc"],
        [/\/\/.*$/, "comment"],
      ],
      doccomment: [
        [/[^/*]+/, "comment.doc"],
        [/\*\//, "comment.doc", "@pop"],
        [/[/*]/, "comment.doc"],
      ],
      comment: [
        [/[^/*]+/, "comment"],
        [/\/\*/, "comment", "@push"],
        [/\*\//, "comment", "@pop"],
        [/[/*]/, "comment"],
      ],
    },
  });

  // Register TOML highlighting aligned with arc-monaco theme tokens
  if (!monaco.languages.getLanguages().some((l) => l.id === "toml")) {
    monaco.languages.register({ id: "toml", extensions: [".toml"], aliases: ["TOML", "toml"] });
    monaco.languages.setLanguageConfiguration("toml", {
      comments: { lineComment: "#" },
      brackets: [
        ["[", "]"],
        ["{", "}"],
      ],
      autoClosingPairs: [
        { open: "[", close: "]" },
        { open: "{", close: "}" },
        { open: '"', close: '"' },
        { open: "'", close: "'" },
      ],
    });
    monaco.languages.setMonarchTokensProvider("toml", {
      tokenizer: {
        root: [
          [/#.*$/, "comment"],
          [/^\s*\[\[[^\]]+\]\]/, "type"],
          [/^\s*\[[^\]]+\]/, "type"],
          [/"/, { token: "string", bracket: "@open", next: "@tomlString" }],
          [/'[^']*'/, "string"],
          [/\b(?:true|false)\b/, "constant"],
          [/-?\d+(?:\.\d+)?/, "number"],
          [/[A-Za-z0-9_-]+(?=\s*=)/, "property"],
          [/[=,.[\]{}]/, "delimiter"],
        ],
        tomlString: [
          [/[^\\"]+/, "string"],
          [/\\./, "string.escape"],
          [/"/, { token: "string", bracket: "@close", next: "@pop" }],
        ],
      },
    });
  }
}
