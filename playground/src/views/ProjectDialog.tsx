import {
  Button,
  DetailSheet,
  EmptyState,
  IconButton,
  List,
  ListItem,
  RelativeTime,
  ResponsiveTabs,
  TemplateGallery,
} from "@barqjs/arc";
import { createSignal } from "@barqjs/core";
import { Download } from "@barqjs/lucide/icons/download";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";

import type { SavedProject } from "../compact/projects.ts";
import { hasApp } from "../compact/workspace.ts";
import type { ExampleWorkspace } from "../examples/index.ts";

export interface ProjectDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly examples: readonly ExampleWorkspace[];
  readonly savedProjects: readonly SavedProject[];
  readonly onSelectExample: (example: ExampleWorkspace) => void;
  readonly onSelectSaved: (project: SavedProject) => void;
  readonly onDeleteSaved: (id: string) => void;
  readonly onExportZip: () => void;
}

function exampleDescription(example: ExampleWorkspace): string {
  const contracts = example.contracts.map((c) => `${c}.compact`).join(", ");
  return `${example.description} ${contracts}${hasApp(Object.keys(example.files)) ? ", with a React dApp" : ""}.`;
}

/** Workspaces: the examples as a gallery, and the projects saved in this browser. */
export function ProjectDialog(props: ProjectDialogProps) {
  const [tab, setTab] = createSignal("examples");
  const categories = () =>
    [...new Set(props.examples.map((ex) => ex.category))].map((category) => ({
      key: category,
      label: category,
    }));
  function open(run: () => void): void {
    run();
    props.onOpenChange(false);
  }

  return (
    <DetailSheet
      open={props.open}
      onOpenChange={props.onOpenChange}
      size="xl"
      heading="Workspaces"
      description="Start from a compiled Midnight example, or open a project saved in this browser."
      footer={
        <Button size="sm" variant="outline" onPress={props.onExportZip}>
          <Download aria-hidden="true" />
          Export as ZIP
        </Button>
      }
    >
      <ResponsiveTabs
        aria-label="Workspace sources"
        selectedKey={tab()}
        onSelectionChange={(key) => setTab(String(key))}
        items={[
          { id: "examples", label: "Examples", count: props.examples.length },
          { id: "saved", label: "Saved", count: props.savedProjects.length },
        ]}
      >
        {(active) =>
          active.id === "examples" ? (
            <TemplateGallery
              label="Examples"
              cardsLabel="Examples"
              startLabel="Open this example"
              categories={categories()}
              templates={props.examples.map((ex) => ({
                key: ex.id,
                name: ex.name,
                description: exampleDescription(ex),
                category: ex.category,
              }))}
              onStart={(chosen) => {
                const example = props.examples.find((ex) => ex.id === chosen?.key);
                if (example !== undefined) open(() => props.onSelectExample(example));
              }}
            />
          ) : props.savedProjects.length === 0 ? (
            <EmptyState
              placement="section"
              icon={<FolderOpen />}
              heading="Nothing saved yet"
              description="Mod+S saves the workspace in this browser."
            />
          ) : (
            <List
              aria-label="Saved projects"
              items={props.savedProjects}
              getKey={(project: SavedProject) => project.id}
              getTextValue={(project: SavedProject) => project.name}
              divided
            >
              {(project: SavedProject) => (
                <ListItem
                  size="sm"
                  title={project.name}
                  description={
                    <>
                      {`${String(Object.keys(project.files).length)} files, saved `}
                      <RelativeTime value={project.updatedAt} />
                    </>
                  }
                  actions={
                    <>
                      <Button
                        size="xs"
                        variant="outline"
                        onPress={() => open(() => props.onSelectSaved(project))}
                      >
                        <FolderOpen aria-hidden="true" />
                        Open
                      </Button>
                      <IconButton
                        label={`Delete ${project.name}`}
                        size="xs"
                        variant="ghost"
                        onPress={() => props.onDeleteSaved(project.id)}
                      >
                        <Trash2 />
                      </IconButton>
                    </>
                  }
                />
              )}
            </List>
          )
        }
      </ResponsiveTabs>
    </DetailSheet>
  );
}
