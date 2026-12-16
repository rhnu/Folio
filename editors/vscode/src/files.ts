import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import * as vscode from 'vscode';
import type { LanguageClient } from 'vscode-languageclient/node';
import { ancestors, ManifestDiscovery } from './discovery';

function watch(pattern: vscode.GlobPattern, changed: (uris: string[]) => void): vscode.Disposable {
  const watcher = vscode.workspace.createFileSystemWatcher(pattern);
  const pending = new Set<string>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const collect = (uri: vscode.Uri) => {
    if (uri.scheme !== 'file') { return; }
    pending.add(uri.toString());
    timer ??= setTimeout(() => {
      timer = undefined;
      const uris = [...pending];
      pending.clear();
      changed(uris);
    }, 40);
  };
  watcher.onDidCreate(collect);
  watcher.onDidChange(collect);
  watcher.onDidDelete(collect);
  return vscode.Disposable.from(watcher, new vscode.Disposable(() => clearTimeout(timer)));
}

export function isSource(document: vscode.TextDocument): boolean {
  return document.uri.scheme === 'file' && document.languageId === 'papyrus';
}

export function configuredManifest(folder: vscode.WorkspaceFolder): string | undefined {
  const value = vscode.workspace.getConfiguration('folio.server', folder.uri).get<string>('manifestPath', '').trim();
  return value ? path.resolve(folder.uri.fsPath, value) : undefined;
}

/** Discovery runs only until the first candidate. Thereafter the LSP routes all open files. */
export class ProjectDiscovery implements vscode.Disposable {
  private readonly manifests = new ManifestDiscovery(async (file) => {
    try { return (await fs.stat(file)).isFile(); }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') { return false; }
      throw error;
    }
  });
  private readonly workspace: vscode.Disposable;
  private readonly outside = new Map<string, vscode.Disposable>();

  constructor(private readonly changed: (uris: string[]) => void) {
    this.workspace = watch('**/folio.toml', this.onChange);
  }

  private readonly onChange = (uris: string[]) => {
    this.manifests.reset();
    this.changed(uris);
  };

  async candidate(document: vscode.TextDocument): Promise<string | undefined> {
    const folder = vscode.workspace.getWorkspaceFolder(document.uri);
    const explicit = folder && configuredManifest(folder);
    return explicit ?? this.manifests.nearest(document.uri.fsPath, folder?.uri.fsPath);
  }

  /** Workspace globs do not cover loose files. Watch only the manifest in each ancestor. */
  updateLooseFiles(): void {
    const parents = new Set<string>();
    for (const document of vscode.workspace.textDocuments) {
      if (!isSource(document) || vscode.workspace.getWorkspaceFolder(document.uri)) { continue; }
      for (const directory of ancestors(document.uri.fsPath)) { parents.add(directory); }
    }
    for (const [directory, watcher] of this.outside) {
      if (!parents.has(directory)) {
        watcher.dispose();
        this.manifests.unwatch(directory);
        this.outside.delete(directory);
      }
    }
    for (const directory of parents) {
      if (this.outside.has(directory)) { continue; }
      const pattern = new vscode.RelativePattern(vscode.Uri.file(directory), 'folio.toml');
      this.outside.set(directory, watch(pattern, this.onChange));
    }
  }

  reset(): void {
    this.manifests.reset();
    this.updateLooseFiles();
  }

  dispose(): void {
    this.workspace.dispose();
    for (const watcher of this.outside.values()) { watcher.dispose(); }
    this.outside.clear();
  }
}

/** Workspace search alone needs a list of unopened projects and their source invalidations. */
export class WorkspaceSymbols {
  private discovery?: Promise<void>;
  private watcher?: vscode.Disposable;
  private scan?: vscode.CancellationTokenSource;

  constructor(private readonly output: vscode.LogOutputChannel) {}

  prepare(client: LanguageClient): Promise<void> {
    if (this.discovery) { return this.discovery; }
    this.scan = new vscode.CancellationTokenSource();
    const token = this.scan.token;
    this.discovery = this.discover(client, token).catch((error: unknown) => {
      if (token.isCancellationRequested) { return; }
      this.output.error('Could not discover workspace symbols', error);
      this.reset();
    });
    return this.discovery;
  }

  private async discover(client: LanguageClient, token: vscode.CancellationToken): Promise<void> {
    this.watcher = watch('**/*.[pP][sS][cC]', (uris) => {
      void client.sendNotification('folio/symbolFilesChanged', { uris })
        .catch((error: unknown) => this.output.error('Could not update workspace symbols', error));
    });
    const files = await vscode.workspace.findFiles('**/folio.toml', undefined, undefined, token);
    if (token.isCancellationRequested) { return; }
    const uris = files.filter((file) => file.scheme === 'file').map((file) => file.toString());
    await client.sendNotification('folio/workspaceManifests', { uris });
  }

  reset(): void {
    this.scan?.cancel();
    this.scan?.dispose();
    this.scan = undefined;
    this.watcher?.dispose();
    this.watcher = undefined;
    this.discovery = undefined;
  }
}
