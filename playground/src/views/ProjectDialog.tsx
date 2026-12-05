import {
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  ResponsiveTabs,
  Text,
} from "@barqjs/arc";
import { For, Show, createSignal } from "@barqjs/core";
import { Download } from "@barqjs/lucide/icons/download";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";

import type { SavedProject } from "../compact/projects.ts";
import { hasApp } from "../compact/workspace.ts";
import type { ExampleWorkspace } from "../examples/index.ts";
import { shell } from "../shell.ts";

export interface ProjectDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly examples: readonly ExampleWorkspace[];
  readonly savedProjects: readonly SavedProject[];
  readonly currentName: string;
  readonly onSelectExample: (example: ExampleWorkspace) => void;
  readonly onSelectSaved: (project: SavedProject) => void;
  readonly onDeleteSaved: (id: string) => void;
  readonly onExportZip: () => void;
}

export function ProjectDialog(props: ProjectDialogProps) {
  const [tab, setTab] = createSignal("examples");

  return (
    <Dialog isOpen={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent
        aria-label="Midnight Workspaces & Examples"
        style={{ maxWidth: "46rem", width: "92vw" }}
      >
        <DialogHeader>
          <DialogTitle>Midnight Workspaces &amp; Examples</DialogTitle>
          <DialogDescription>
            Load a real compiled Midnight Compact contract workspace, switch saved projects, or
            export a ZIP archive.
          </DialogDescription>
        </DialogHeader>

        <ResponsiveTabs
          aria-label="Workspace sources"
          selectedKey={tab()}
          onSelectionChange={(k) => setTab(String(k))}
          items={[
            { id: "examples", label: `Midnight Examples (${props.examples.length})` },
            { id: "saved", label: `Saved Projects (${props.savedProjects.length})` },
          ]}
        >
          {(activeTab) => {
            if (activeTab.id === "examples") {
              return (
                <div style="display:grid;grid-template-columns:repeat(auto-fill,minmax(250px,1fr));gap:10px;padding-top:10px;max-height:52vh;overflow-y:auto;">
                  <For each={props.examples}>
                    {(ex) => (
                      <button
                        type="button"
                        class={shell.card}
                        style="text-align:left;cursor:pointer;"
                        onClick={() => {
                          props.onSelectExample(ex);
                          props.onOpenChange(false);
                        }}
                      >
                        <div class={shell.rowBetween}>
                          <strong style="font-size:13px;">{ex.name}</strong>
                          <Badge variant="secondary">{ex.category}</Badge>
                        </div>
                        <Text size="xs" color="muted">
                          {ex.description}
                        </Text>
                        <div class={shell.rowWrap}>
                          <For each={ex.contracts}>
                            {(c) => <span class={shell.optionTag}>{c}.compact</span>}
                          </For>
                          <Show when={hasApp(Object.keys(ex.files))}>
                            <span class={shell.optionTag}>Live React dApp</span>
                          </Show>
                        </div>
                      </button>
                    )}
                  </For>
                </div>
              );
            }

            return (
              <div style="display:flex;flex-direction:column;gap:8px;padding-top:10px;max-height:52vh;overflow-y:auto;">
                <Show
                  when={props.savedProjects.length > 0}
                  fallback={
                    <Text size="sm" color="muted">
                      No saved projects in browser storage yet — press ⌘S to save your workspace.
                    </Text>
                  }
                >
                  <For each={props.savedProjects}>
                    {(proj) => (
                      <div class={shell.card}>
                        <div class={shell.rowBetween}>
                          <div>
                            <strong style="font-size:13px;">{proj.name}</strong>
                            <div style="font-size:11px;color:var(--muted-foreground);">
                              Updated {new Date(proj.updatedAt).toLocaleString()} ·{" "}
                              {Object.keys(proj.files).length} files
                            </div>
                          </div>
                          <div class={shell.rowWrap}>
                            <Button
                              size="sm"
                              variant="outline"
                              onPress={() => {
                                props.onSelectSaved(proj);
                                props.onOpenChange(false);
                              }}
                            >
                              <FolderOpen size={12} /> Open
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              onPress={() => props.onDeleteSaved(proj.id)}
                            >
                              <Trash2 size={12} />
                            </Button>
                          </div>
                        </div>
                      </div>
                    )}
                  </For>
                </Show>
              </div>
            );
          }}
        </ResponsiveTabs>

        <DialogFooter>
          <div class={shell.rowBetween} style="width:100%;">
            <Button size="sm" variant="outline" onPress={props.onExportZip}>
              <Download size={13} /> Export current as ZIP
            </Button>
            <Button size="sm" variant="ghost" onPress={() => props.onOpenChange(false)}>
              Close
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
