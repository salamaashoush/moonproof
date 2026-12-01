import * as vscode from "vscode";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from "vscode-languageclient/node";

let client: LanguageClient | undefined;
let statusBarItem: vscode.StatusBarItem | undefined;
let moonproofTerminal: vscode.Terminal | undefined;

function getMoonproofPath(): string {
  const configured = vscode.workspace
    .getConfiguration("moonproof")
    .get<string>("path", "moonproof")
    .trim();
  return configured.length > 0 ? configured : "moonproof";
}

function getWorkspaceRoot(): string | undefined {
  const activeUri = vscode.window.activeTextEditor?.document.uri;
  if (activeUri) {
    const folder = vscode.workspace.getWorkspaceFolder(activeUri);
    if (folder) {
      return folder.uri.fsPath;
    }
  }
  return vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
}

function runMoonproofCliCommand(args: string[]): void {
  const binary = getMoonproofPath();
  const cwd = getWorkspaceRoot();

  if (!moonproofTerminal || moonproofTerminal.exitStatus !== undefined) {
    moonproofTerminal = vscode.window.createTerminal({
      name: "Moonproof",
      cwd,
    });
  }

  moonproofTerminal.show(true);
  const quotedBinary = binary.includes(" ") ? `"${binary}"` : binary;
  moonproofTerminal.sendText(`${quotedBinary} ${args.join(" ")}`, true);
}

function createLanguageClient(context: vscode.ExtensionContext): LanguageClient {
  const command = getMoonproofPath();

  const serverOptions: ServerOptions = {
    run: {
      command,
      args: ["lsp"],
      transport: TransportKind.stdio,
    },
    debug: {
      command,
      args: ["lsp"],
      transport: TransportKind.stdio,
    },
  };

  const watcher = vscode.workspace.createFileSystemWatcher(
    "**/{moonproof.toml,moonproof.lock,.moonproof-profile,*.compact}"
  );
  context.subscriptions.push(watcher);

  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ scheme: "file", language: "compact" }],
    synchronize: {
      fileEvents: watcher,
    },
    outputChannelName: "Moonproof Compact LSP",
  };

  return new LanguageClient(
    "moonproof",
    "Moonproof Compact Language Server",
    serverOptions,
    clientOptions
  );
}

async function startServer(context: vscode.ExtensionContext): Promise<void> {
  if (client) {
    await stopServer();
  }

  if (statusBarItem) {
    statusBarItem.text = "$(sync~spin) Moonproof";
    statusBarItem.tooltip = "Starting Moonproof Compact Language Server...";
    statusBarItem.show();
  }

  const nextClient = createLanguageClient(context);
  client = nextClient;

  try {
    await nextClient.start();
    if (statusBarItem) {
      statusBarItem.text = "$(check) Moonproof";
      statusBarItem.tooltip =
        "Moonproof Compact Language Server is running (click to restart)";
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (statusBarItem) {
      statusBarItem.text = "$(warning) Moonproof";
      statusBarItem.tooltip = `Moonproof LSP failed to start: ${message}`;
    }
    const selection = await vscode.window.showErrorMessage(
      `Failed to start Moonproof Compact Language Server (\`${getMoonproofPath()} lsp\`): ${message}`,
      "Open Settings",
      "Retry"
    );
    if (selection === "Open Settings") {
      await vscode.commands.executeCommand(
        "workbench.action.openSettings",
        "moonproof.path"
      );
    } else if (selection === "Retry") {
      await startServer(context);
    }
  }
}

async function stopServer(): Promise<void> {
  if (!client) {
    return;
  }
  const active = client;
  client = undefined;
  try {
    await active.stop();
  } catch {
    // Ignore shutdown races when restarting or disposing.
  }
}

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  statusBarItem = vscode.window.createStatusBarItem(
    vscode.StatusBarAlignment.Left,
    100
  );
  statusBarItem.command = "moonproof.restartServer";
  context.subscriptions.push(statusBarItem);

  context.subscriptions.push(
    vscode.commands.registerCommand("moonproof.profile", () => {
      runMoonproofCliCommand(["profile"]);
    }),
    vscode.commands.registerCommand("moonproof.test", () => {
      runMoonproofCliCommand(["test"]);
    }),
    vscode.commands.registerCommand("moonproof.audit", () => {
      runMoonproofCliCommand(["audit"]);
    }),
    vscode.commands.registerCommand("moonproof.check", () => {
      runMoonproofCliCommand(["check"]);
    }),
    vscode.commands.registerCommand("moonproof.fmt", () => {
      runMoonproofCliCommand(["fmt"]);
    }),
    vscode.commands.registerCommand("moonproof.restartServer", async () => {
      await startServer(context);
    }),
    vscode.workspace.onDidChangeConfiguration(async (event) => {
      if (event.affectsConfiguration("moonproof.path")) {
        await startServer(context);
      }
    }),
    vscode.window.onDidCloseTerminal((closed) => {
      if (closed === moonproofTerminal) {
        moonproofTerminal = undefined;
      }
    })
  );

  await startServer(context);
}

export async function deactivate(): Promise<void> {
  await stopServer();
}
