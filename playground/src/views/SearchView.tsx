import { EmptyState, Input } from "@barqjs/arc";
import { For, Show, createMemo, createSignal } from "@barqjs/core";
import { Search } from "@barqjs/lucide/icons/search";

import { shell, viewHeader } from "../shell.ts";

export interface SearchViewProps {
  readonly files: () => readonly string[];
  readonly read: (path: string) => string | undefined;
  readonly onOpen: (path: string, line: number) => void;
}

interface SearchHit {
  readonly path: string;
  readonly line: number;
  readonly preview: string;
}

export function SearchView(props: SearchViewProps) {
  const [query, setQuery] = createSignal("");

  const hits = createMemo<SearchHit[]>(() => {
    const q = query().trim().toLowerCase();
    if (!q) return [];
    const results: SearchHit[] = [];
    for (const path of props.files()) {
      const content = props.read(path) ?? "";
      const lines = content.split("\n");
      for (let i = 0; i < lines.length; i++) {
        const line = lines[i]!;
        if (line.toLowerCase().includes(q)) {
          results.push({ path, line: i + 1, preview: line.trim() });
          if (results.length >= 200) return results;
        }
      }
    }
    return results;
  });

  return (
    <div class={shell.view}>
      <div class={viewHeader.header}>
        <span class={viewHeader.title}>Search</span>
      </div>
      <div class={shell.section}>
        <Input
          size="sm"
          aria-label="Search workspace files"
          placeholder="Search across .compact, .ts, .toml…"
          value={query()}
          onInput={(e) => setQuery((e.currentTarget as HTMLInputElement).value)}
        />
      </div>
      <div class={shell.scroll}>
        <Show
          when={query().trim().length > 0}
          fallback={
            <EmptyState
              placement="section"
              icon={<Search />}
              heading="Search workspace"
              description="Find circuits, witnesses, ledger fields, or tests across all files."
            />
          }
        >
          <Show
            when={hits().length > 0}
            fallback={
              <EmptyState
                placement="section"
                icon={<Search />}
                heading="No matches"
                description={`Nothing matched "${query()}".`}
              />
            }
          >
            <div style="padding:6px;">
              <For each={hits()}>
                {(hit) => (
                  <button
                    type="button"
                    class={shell.optionRow}
                    onClick={() => props.onOpen(hit.path, hit.line)}
                  >
                    <div class={shell.optionText}>
                      <span class={shell.optionTitle}>
                        {hit.path}:{hit.line}
                      </span>
                      <span class={shell.optionDesc}>{hit.preview}</span>
                    </div>
                  </button>
                )}
              </For>
            </div>
          </Show>
        </Show>
      </div>
    </div>
  );
}
