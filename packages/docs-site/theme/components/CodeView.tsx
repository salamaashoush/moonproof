import type { CodeLanguage } from '../data/landingData';

interface Token {
  type:
    | 'plain'
    | 'comment'
    | 'string'
    | 'keyword'
    | 'type'
    | 'number'
    | 'attr'
    | 'fn'
    | 'key';
  value: string;
}

const KEYWORDS_BY_LANG: Record<string, Set<string>> = {
  rust: new Set([
    'as',
    'async',
    'await',
    'const',
    'crate',
    'else',
    'enum',
    'false',
    'fn',
    'for',
    'if',
    'impl',
    'in',
    'let',
    'loop',
    'match',
    'mod',
    'move',
    'mut',
    'pub',
    'ref',
    'return',
    'self',
    'Self',
    'struct',
    'trait',
    'true',
    'type',
    'use',
    'where',
    'while',
  ]),
  typescript: new Set([
    'as',
    'async',
    'await',
    'const',
    'else',
    'export',
    'false',
    'for',
    'from',
    'function',
    'if',
    'import',
    'in',
    'let',
    'new',
    'null',
    'of',
    'return',
    'throw',
    'true',
    'try',
    'type',
    'typeof',
    'undefined',
    'void',
    'while',
  ]),
  python: new Set([
    'and',
    'as',
    'assert',
    'async',
    'await',
    'class',
    'def',
    'elif',
    'else',
    'False',
    'for',
    'from',
    'if',
    'import',
    'in',
    'is',
    'None',
    'not',
    'or',
    'pass',
    'raise',
    'return',
    'True',
    'with',
  ]),
  go: new Set([
    'case',
    'const',
    'defer',
    'else',
    'false',
    'for',
    'func',
    'if',
    'import',
    'interface',
    'map',
    'nil',
    'package',
    'range',
    'return',
    'struct',
    'switch',
    'true',
    'type',
    'var',
  ]),
  kotlin: new Set([
    'as',
    'class',
    'else',
    'false',
    'for',
    'fun',
    'if',
    'import',
    'in',
    'is',
    'null',
    'object',
    'return',
    'suspend',
    'to',
    'true',
    'val',
    'var',
    'when',
  ]),
  swift: new Set([
    'async',
    'await',
    'case',
    'class',
    'else',
    'enum',
    'false',
    'for',
    'func',
    'guard',
    'if',
    'import',
    'in',
    'let',
    'nil',
    'return',
    'struct',
    'throws',
    'true',
    'try',
    'var',
  ]),
  csharp: new Set([
    'async',
    'await',
    'class',
    'else',
    'false',
    'for',
    'foreach',
    'if',
    'new',
    'null',
    'public',
    'return',
    'throw',
    'true',
    'using',
    'var',
    'void',
  ]),
  ruby: new Set([
    'and',
    'assert',
    'begin',
    'class',
    'def',
    'do',
    'else',
    'elsif',
    'end',
    'false',
    'if',
    'in',
    'module',
    'nil',
    'not',
    'or',
    'raise',
    'require',
    'return',
    'true',
    'unless',
  ]),
  dart: new Set([
    'as',
    'async',
    'await',
    'class',
    'const',
    'else',
    'false',
    'final',
    'for',
    'if',
    'import',
    'in',
    'is',
    'new',
    'null',
    'return',
    'throw',
    'true',
    'var',
    'void',
  ]),
  compact: new Set([
    'assert',
    'circuit',
    'const',
    'disclose',
    'else',
    'export',
    'false',
    'if',
    'import',
    'ledger',
    'pragma',
    'return',
    'struct',
    'true',
    'witness',
  ]),
};

const BASH_COMMANDS = new Set([
  'moonproof',
  'cargo',
  'bun',
  'npm',
  'curl',
  'brew',
  'docker',
  'pip',
  'go',
  'dotnet',
  'gem',
  'dart',
]);

function tokenizeTomlValue(value: string): Token[] {
  const tokens: Token[] = [];
  const regex =
    /("[^"]*"|'[^']*'|\b[a-zA-Z0-9_-]+(?=\s*=)|\b(?:true|false)\b|\b\d+(?:\.\d+)?\b)/g;
  let lastIndex = 0;
  let match = regex.exec(value);
  while (match !== null) {
    if (match.index > lastIndex) {
      tokens.push({
        type: 'plain',
        value: value.slice(lastIndex, match.index),
      });
    }
    const val = match[0];
    if (val.startsWith('"') || val.startsWith("'")) {
      tokens.push({ type: 'string', value: val });
    } else if (val === 'true' || val === 'false') {
      tokens.push({ type: 'keyword', value: val });
    } else if (/^\d/.test(val)) {
      tokens.push({ type: 'number', value: val });
    } else {
      tokens.push({ type: 'key', value: val });
    }
    lastIndex = regex.lastIndex;
    match = regex.exec(value);
  }
  if (lastIndex < value.length) {
    tokens.push({ type: 'plain', value: value.slice(lastIndex) });
  }
  return tokens;
}

function tokenizeLine(line: string, language: CodeLanguage): Token[] {
  if (language === 'toml') {
    const trimmed = line.trimStart();
    if (trimmed.startsWith('#')) {
      return [{ type: 'comment', value: line }];
    }
    if (trimmed.startsWith('[')) {
      return [{ type: 'attr', value: line }];
    }
    const commentIdx = line.indexOf(' #');
    const mainPart = commentIdx >= 0 ? line.slice(0, commentIdx) : line;
    const commentPart = commentIdx >= 0 ? line.slice(commentIdx) : '';
    const eqIdx = mainPart.indexOf('=');
    const tokens: Token[] = [];
    if (eqIdx > 0) {
      const left = mainPart.slice(0, eqIdx);
      const right = mainPart.slice(eqIdx + 1);
      tokens.push(
        { type: 'key', value: left },
        { type: 'plain', value: '=' },
        ...tokenizeTomlValue(right),
      );
    } else {
      tokens.push({ type: 'plain', value: mainPart });
    }
    if (commentPart) {
      tokens.push({ type: 'comment', value: commentPart });
    }
    return tokens;
  }

  if (language === 'json') {
    const tokens: Token[] = [];
    const regex = /("[^"]*")(\s*:)?|\b(true|false|null)\b|\b\d+\b/g;
    let lastIndex = 0;
    let match = regex.exec(line);
    while (match !== null) {
      if (match.index > lastIndex) {
        tokens.push({
          type: 'plain',
          value: line.slice(lastIndex, match.index),
        });
      }
      if (match[1] && match[2]) {
        tokens.push({ type: 'key', value: match[1] });
        tokens.push({ type: 'plain', value: match[2] });
      } else if (match[1]) {
        tokens.push({ type: 'string', value: match[1] });
      } else if (match[3]) {
        tokens.push({ type: 'keyword', value: match[3] });
      } else {
        tokens.push({ type: 'number', value: match[0] });
      }
      lastIndex = regex.lastIndex;
      match = regex.exec(line);
    }
    if (lastIndex < line.length) {
      tokens.push({ type: 'plain', value: line.slice(lastIndex) });
    }
    return tokens.length > 0 ? tokens : [{ type: 'plain', value: '' }];
  }

  if (language === 'bash') {
    const trimmed = line.trimStart();
    if (trimmed.startsWith('#')) {
      return [{ type: 'comment', value: line }];
    }
    const tokens: Token[] = [];
    const regex =
      /("[^"]*"|'[^']*'|--?[a-zA-Z0-9-]+|\$[A-Z0-9_]+|\b[A-Z][A-Z0-9_]+(?==)|\b[a-z][a-zA-Z0-9_-]*\b)/g;
    let lastIndex = 0;
    let match = regex.exec(line);
    while (match !== null) {
      if (match.index > lastIndex) {
        tokens.push({
          type: 'plain',
          value: line.slice(lastIndex, match.index),
        });
      }
      const val = match[0];
      if (val.startsWith('"') || val.startsWith("'")) {
        tokens.push({ type: 'string', value: val });
      } else if (val.startsWith('-')) {
        tokens.push({ type: 'attr', value: val });
      } else if (val.startsWith('$') || /^[A-Z][A-Z0-9_]+$/.test(val)) {
        tokens.push({ type: 'type', value: val });
      } else if (BASH_COMMANDS.has(val)) {
        tokens.push({ type: 'keyword', value: val });
      } else {
        tokens.push({ type: 'plain', value: val });
      }
      lastIndex = regex.lastIndex;
      match = regex.exec(line);
    }
    if (lastIndex < line.length) {
      tokens.push({ type: 'plain', value: line.slice(lastIndex) });
    }
    return tokens.length > 0 ? tokens : [{ type: 'plain', value: '' }];
  }

  const kwSet = KEYWORDS_BY_LANG[language] ?? KEYWORDS_BY_LANG.typescript;
  const usesHashComments = language === 'python' || language === 'ruby';
  const regex = usesHashComments
    ? /(#.*$|@[a-zA-Z_][a-zA-Z0-9_.]*|f?"[^"]*"|f?'[^']*'|0x[0-9a-fA-F_]+[uU]?[lL]?n?|\b\d+(?:\.\d+)?\b|\b[A-Z][A-Za-z0-9_]*\b|\b[a-z_][a-zA-Z0-9_]*[?!]?(?![a-zA-Z0-9_]))/g
    : /(\/\/.*$|#\[[^\]]*\]|@[a-zA-Z_][a-zA-Z0-9_]*|\$"[^"]*"|"[^"]*"|'[^']*'|`[^`]*`|0x[0-9a-fA-F_]+[uU]?[lL]?n?|\b\d+(?:\.\d+)?[uU]?[lL]?n?\b|\b[A-Z][A-Za-z0-9_]*\b|\b[a-z_][a-zA-Z0-9_]*!?(?=\s*\()|\b[a-z_][a-zA-Z0-9_]*\b)/g;

  const tokens: Token[] = [];
  let lastIndex = 0;
  let match = regex.exec(line);
  while (match !== null) {
    if (match.index > lastIndex) {
      tokens.push({
        type: 'plain',
        value: line.slice(lastIndex, match.index),
      });
    }
    const val = match[0];
    if (val.startsWith('//') || (usesHashComments && val.startsWith('#'))) {
      tokens.push({ type: 'comment', value: val });
    } else if (val.startsWith('#[') || val.startsWith('@')) {
      tokens.push({ type: 'attr', value: val });
    } else if (
      val.startsWith('"') ||
      val.startsWith("'") ||
      val.startsWith('`') ||
      val.startsWith('$"') ||
      val.startsWith('f"') ||
      val.startsWith("f'")
    ) {
      tokens.push({ type: 'string', value: val });
    } else if (/^(?:0x|\d)/.test(val)) {
      tokens.push({ type: 'number', value: val });
    } else if (kwSet.has(val)) {
      tokens.push({ type: 'keyword', value: val });
    } else if (/^[A-Z]/.test(val)) {
      tokens.push({ type: 'type', value: val });
    } else if (
      val.endsWith('!') ||
      val.endsWith('?') ||
      line[regex.lastIndex] === '('
    ) {
      tokens.push({ type: 'fn', value: val });
    } else {
      tokens.push({ type: 'plain', value: val });
    }
    lastIndex = regex.lastIndex;
    match = regex.exec(line);
  }
  if (lastIndex < line.length) {
    tokens.push({ type: 'plain', value: line.slice(lastIndex) });
  }
  return tokens.length > 0 ? tokens : [{ type: 'plain', value: '' }];
}

interface CodeLineEntry {
  number: number;
  tokens: Array<Token & { offset: number }>;
}

function buildLines(code: string, language: CodeLanguage): CodeLineEntry[] {
  const rawLines = code.split('\n');
  const result: CodeLineEntry[] = [];
  for (let i = 0; i < rawLines.length; i++) {
    const rawTokens = tokenizeLine(rawLines[i]!, language);
    let offset = 0;
    const tokens = rawTokens.map((tok) => {
      const entry = { ...tok, offset };
      offset += tok.value.length || 1;
      return entry;
    });
    result.push({ number: i + 1, tokens });
  }
  return result;
}

interface CodeViewProps {
  code: string;
  language: CodeLanguage;
  showLineNumbers?: boolean;
}

export function CodeView({
  code,
  language,
  showLineNumbers = true,
}: CodeViewProps) {
  const lines = buildLines(code, language);

  return (
    <pre className="mp-codeview" data-lang={language}>
      <code>
        {lines.map((line) => (
          <span key={line.number} className="mp-code-line">
            {showLineNumbers && (
              <span className="mp-code-ln" aria-hidden="true">
                {line.number}
              </span>
            )}
            <span className="mp-code-content">
              {line.tokens.map((tok) =>
                tok.type === 'plain' ? (
                  <span key={tok.offset}>{tok.value}</span>
                ) : (
                  <span key={tok.offset} className={`mp-tok-${tok.type}`}>
                    {tok.value}
                  </span>
                ),
              )}
            </span>
          </span>
        ))}
      </code>
    </pre>
  );
}
