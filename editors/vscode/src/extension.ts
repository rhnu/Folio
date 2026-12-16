import * as path from 'node:path';
import * as vscode from 'vscode';
import type { LanguageClient, LanguageClientOptions, ServerOptions } from 'vscode-languageclient/node';
import { navigationCommands, readEditorOptions } from './editorOptions';
import { resolveExecutable } from './executable';
import { editorFeatures } from './features';
import { configuredManifest, isSource, ProjectDiscovery, WorkspaceSymbols } from './files';
import { DeclarationDocuments, registerNavigation } from './navigation';
import { ServerStatusTracker, statusLabel } from './serverStatus';

let session: FolioSession | undefined;

function readEditorSettings(folder?: vscode.WorkspaceFolder) {
  const settings = vscode.workspace.getConfiguration('folio.editor', folder?.uri);
  return readEditorOptions((key, fallback) => settings.get<boolean>(key, fallback));
}

/** One transport serves all projects. The server confirms the owner of each open source. */
class FolioSession {
  private readonly output = vscode.window.createOutputChannel('Folio Language Server', { log: true });
  private readonly status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left);
  private readonly projects = new ServerStatusTracker();
  private readonly symbols = new WorkspaceSymbols(this.output);
  private readonly discovery = new ProjectDiscovery((uris) => this.manifestsChanged(uris));
  private readonly declarations = new DeclarationDocuments(() => this.connected());
  private client?: LanguageClient;
  private events: vscode.Disposable[] = [];
  private pending = Promise.resolve();
  private shuttingDown = false;
  private editorOptions?: string;

  constructor(private readonly context: vscode.ExtensionContext) {
    this.status.command = 'folio.showOutput';
    registerNavigation(context, this.output, () => this.connected());
    context.subscriptions.push(
      this.status, this.declarations, this.discovery,
      vscode.workspace.registerTextDocumentContentProvider('folio-declaration', this.declarations),
      vscode.commands.registerCommand('folio.showOutput', () => this.output.show(true)),
      vscode.commands.registerCommand('folio.restartServer', () => this.restart()),
      vscode.workspace.onDidChangeWorkspaceFolders(() => void this.restart()),
      vscode.window.onDidChangeActiveTextEditor(() => this.showActiveStatus()),
      vscode.workspace.onDidOpenTextDocument((document) => {
        if (!isSource(document)) { return; }
        this.projects.forget(document.uri.toString());
        if (!vscode.workspace.getWorkspaceFolder(document.uri)) { this.discovery.updateLooseFiles(); }
        if (!this.client) { void this.startIfNeeded(document); }
      }),
      vscode.workspace.onDidCloseTextDocument((document) => {
        if (!isSource(document)) { return; }
        this.projects.forget(document.uri.toString());
        if (!vscode.workspace.getWorkspaceFolder(document.uri)) { this.discovery.updateLooseFiles(); }
      }),
      vscode.workspace.onDidChangeConfiguration((event) => {
        if (event.affectsConfiguration('folio.server')) {
          void this.restart();
        } else if (event.affectsConfiguration('folio.editor')) {
          this.updateEditorSettings();
        }
      }),
    );
    this.discovery.updateLooseFiles();
  }

  private connected(): LanguageClient | undefined {
    return this.client?.isRunning() ? this.client : undefined;
  }

  private showActiveStatus(changedProject?: string): void {
    const document = vscode.window.activeTextEditor?.document;
    const uri = document?.uri.toString();
    if (changedProject && uri && this.projects.owner(uri) !== changedProject) { return; }
    const status = uri && this.projects.status(uri);
    if (!status) { this.status.hide(); return; }
    this.status.text = statusLabel(status);
    this.status.tooltip = `${vscode.Uri.parse(status.manifest).fsPath}\n${status.message}\nClick to show the language server output.`;
    this.status.show();
  }

  private updateEditorSettings(): void {
    const client = this.connected();
    if (!client) { return; }
    const editor = readEditorSettings(client.clientOptions.workspaceFolder);
    const current = JSON.stringify(editor);
    if (current === this.editorOptions) { return; }
    this.editorOptions = current;
    void client.sendNotification('workspace/didChangeConfiguration', { settings: { folio: { editor } } })
      .catch((error: unknown) => this.output.error('Folio editor configuration update failed', error));
  }

  private manifestsChanged(uris: string[]): void {
    if (this.shuttingDown) { return; }
    const client = this.client;
    if (!client) {
      void this.startIfNeeded();
    } else {
      void client.sendNotification('folio/manifestsChanged', { uris })
        .catch((error: unknown) => this.output.error('Folio project discovery update failed', error));
    }
  }

  /** Serialize discovery, startup, restart and shutdown. Opening another Mod never restarts Folio. */
  startIfNeeded(opened?: vscode.TextDocument): Promise<void> {
    this.pending = this.pending.then(async () => {
      if (this.client || this.shuttingDown) { return; }
      const active = opened ?? vscode.window.activeTextEditor?.document;
      const documents = opened ? [opened] : new Set([active, ...vscode.workspace.textDocuments]);
      for (const document of documents) {
        if (!document || !isSource(document) || document.isClosed) { continue; }
        let manifest;
        try {
          manifest = await this.discovery.candidate(document);
        } catch (error) {
          this.output.error(`Could not inspect Folio manifests for ${document.uri.fsPath}`, error);
          continue;
        }
        if (this.shuttingDown) { return; }
        if (!manifest || document.isClosed) { continue; }
        await this.start(vscode.workspace.getWorkspaceFolder(document.uri), manifest);
        return;
      }
    }).catch((error: unknown) => {
      if (this.shuttingDown) { return; }
      this.output.error('Folio LSP startup failed', error);
      const message = error instanceof Error ? error.message : String(error);
      void vscode.window.showErrorMessage(`Folio LSP: ${message}`, 'Show Output').then((choice) => {
        if (choice === 'Show Output') { this.output.show(true); }
      });
    });
    return this.pending;
  }

  private restart(): Promise<void> {
    this.discovery.reset();
    this.pending = this.pending.then(() => this.stop());
    return this.startIfNeeded();
  }

  private async start(folder: vscode.WorkspaceFolder | undefined, manifest: string): Promise<void> {
    const settings = vscode.workspace.getConfiguration('folio.server', folder?.uri);
    const launch = await resolveExecutable(settings.get<string>('path', '').trim(), this.context);
    if (this.shuttingDown) { return; }
    // Keep the language client and protocol modules off the standalone highlighting path.
    const { LanguageClient: Client, RevealOutputChannelOn, State }: typeof import('vscode-languageclient/node') =
      require('vscode-languageclient/node');
    const roots = (vscode.workspace.workspaceFolders ?? []).filter((item) => item.uri.scheme === 'file');
    const folders = roots.map((item) => item.uri.toString());
    const manifests = roots.flatMap((item) => {
      const value = configuredManifest(item);
      return value ? [{ folder: item.uri.toString(), manifest: vscode.Uri.file(value).toString() }] : [];
    });
    const args = ['--log-filter', settings.get<string>('logFilter', 'info').trim() || 'info'];
    if (folders.length === 1 && manifests.length === 1) {
      args.push('--manifest-path', vscode.Uri.parse(manifests[0].manifest).fsPath);
    }
    args.push('lsp');
    const serverOptions: ServerOptions = {
      command: launch.command, args, options: { cwd: folder?.uri.fsPath ?? path.dirname(manifest) },
    };
    const options: LanguageClientOptions = {
      // Include external PSC dependencies. Only Rust interprets the selected providers.
      documentSelector: [
        { scheme: 'file', language: 'papyrus' }, { scheme: 'folio-declaration', language: 'papyrus' },
      ],
      workspaceFolder: folder,
      outputChannel: this.output,
      revealOutputChannelOn: RevealOutputChannelOn.Error,
      initializationOptions: () => {
        const editor = readEditorSettings(folder);
        this.editorOptions = JSON.stringify(editor);
        return { folio: {
          multiProject: true, folders, manifests, editor, clientCommands: true,
          declarationDocuments: true, status: true,
        } };
      },
      markdown: { isTrusted: { enabledCommands: navigationCommands }, supportHtml: false },
      middleware: editorFeatures(this.projects, this.output, () => this.symbols.prepare(client)),
    };
    const client = new Client('folio', 'Folio Language Server', serverOptions, options);
    this.client = client;
    if (launch.configuredPathMissing) {
      this.output.warn(`Configured Folio executable not found: ${launch.configuredPathMissing}. Using ${launch.source}.`);
    }
    this.output.info(`Starting Folio LSP from ${launch.source}: ${launch.command}`);
    // Register before initialize so early project notifications cannot be lost.
    this.events = [
      client.onNotification('folio/ownership', ({ uri, project }: { uri: string; project: string | null }) => {
        this.projects.assign(uri, project);
        this.showActiveStatus();
      }),
      client.onNotification('folio/status', (params: unknown) => {
        if (this.projects.accept(params)) { this.showActiveStatus(params.project); }
      }),
      client.onNotification('folio/projectChanged', ({ project, generation }: { project: string; generation: number }) => {
        this.declarations.refresh(project, generation);
      }),
      client.onNotification('folio/projectRemoved', ({ project }: { project: string }) => {
        this.projects.remove(project);
        this.declarations.remove(project);
        this.showActiveStatus();
      }),
      client.onDidChangeState(({ newState }) => {
        if (newState !== State.Running) {
          this.reset();
          return;
        }
        // Running precedes initialized. Recheck only settings that changed during the handshake.
        void client.start().then(() => {
          if (this.client === client && !this.shuttingDown) { this.updateEditorSettings(); }
        }).catch((error: unknown) => this.output.error('Folio connection failed', error));
      }),
    ];
    try {
      await client.start();
      this.output.info('Folio LSP connected.');
    } catch (error) {
      await this.stop();
      throw error;
    }
  }

  private reset(): void {
    this.declarations.reset();
    this.projects.reset();
    this.symbols.reset();
    this.status.hide();
  }

  private async stop(): Promise<void> {
    const client = this.client;
    this.client = undefined;
    for (const event of this.events) { event.dispose(); }
    this.events = [];
    this.reset();
    await client?.dispose();
  }

  async shutdown(): Promise<void> {
    this.shuttingDown = true;
    try {
      await this.pending;
      await this.stop();
    } finally {
      this.output.dispose();
    }
  }
}

export function activate(context: vscode.ExtensionContext): Promise<void> {
  session = new FolioSession(context);
  return session.startIfNeeded();
}

export async function deactivate(): Promise<void> {
  await session?.shutdown();
  session = undefined;
}
