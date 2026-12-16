import * as vscode from 'vscode';
import type { LanguageClient } from 'vscode-languageclient/node';
import { DeclarationRefresh } from './declarationRefresh';
import {
  declarationProject, declarationText, isLocation, isNavigationUri, isPosition, isRange, ProtocolPosition, ProtocolRange,
} from './editorOptions';

function navigationUri(value: unknown): vscode.Uri {
  if (!isNavigationUri(value)) { throw new Error('Folio navigation requires a source or declaration URI.'); }
  const uri = vscode.Uri.parse(value, true);
  if (!['file', 'folio-declaration'].includes(uri.scheme.toLowerCase()) || !uri.path) {
    throw new Error('Folio navigation received an invalid document URI.');
  }
  return uri;
}

function position(value: ProtocolPosition): vscode.Position {
  return new vscode.Position(value.line, value.character);
}

function range(value: ProtocolRange): vscode.Range {
  return new vscode.Range(position(value.start), position(value.end));
}

/** Fetches declaration snapshots on demand; buffers belong exclusively to the server. */
export class DeclarationDocuments implements vscode.TextDocumentContentProvider, vscode.Disposable {
  private readonly changes = new vscode.EventEmitter<vscode.Uri>();
  private readonly refreshes = new DeclarationRefresh();
  private timer: ReturnType<typeof setTimeout> | undefined;
  private session = 0;
  readonly onDidChange = this.changes.event;

  constructor(private readonly activeClient: () => LanguageClient | undefined) {}

  async provideTextDocumentContent(uri: vscode.Uri, token: vscode.CancellationToken): Promise<string> {
    const client = this.activeClient();
    if (!client) { throw new Error('The Folio language server is not connected.'); }
    const session = this.session;
    const result = await client.sendRequest<unknown>(
      'folio/declarationContent', { uri: uri.toString() }, token,
    );
    if (token.isCancellationRequested || session !== this.session || client !== this.activeClient()) {
      throw new vscode.CancellationError();
    }
    return declarationText(result);
  }

  /** Requery only open declaration buffers when the server's project inputs change. */
  refresh(project: string, generation: number): void {
    if (this.refreshes.request(project, generation)) { this.scheduleRefresh(); }
  }

  remove(project: string): void {
    this.refreshes.remove(project);
    this.scheduleRefresh();
  }

  private scheduleRefresh(): void {
    if (this.timer !== undefined) { return; }
    // Keep the first deadline so sustained edits cannot postpone a refresh forever.
    this.timer = setTimeout(() => {
      this.timer = undefined;
      const changed = this.refreshes.take();
      if (!this.activeClient()) { return; }
      for (const document of vscode.workspace.textDocuments) {
        if (document.uri.scheme !== 'folio-declaration') { continue; }
        const owner = declarationProject(document.uri.toString());
        if (owner && changed.has(owner)) { this.changes.fire(document.uri); }
      }
    }, 40);
  }

  reset(): void {
    this.session += 1;
    if (this.timer !== undefined) { clearTimeout(this.timer); this.timer = undefined; }
    this.refreshes.reset();
  }

  dispose(): void { this.reset(); this.changes.dispose(); }
}

/** Registers a small command allowlist used by server-generated navigation links. */
export function registerNavigation(
  context: vscode.ExtensionContext, output: vscode.LogOutputChannel, activeClient: () => LanguageClient | undefined,
): void {
  const guarded = (name: string, action: (...args: unknown[]) => Promise<unknown>): void => {
    context.subscriptions.push(vscode.commands.registerCommand(name, async (...args: unknown[]) => {
      try {
        return await action(...args);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        output.warn(`${name}: ${message}`);
        void vscode.window.showErrorMessage(message);
        return undefined;
      }
    }));
  };
  const open = async (target: unknown, selection?: unknown): Promise<void> => {
    const uri = navigationUri(target);
    if (selection !== undefined && !isRange(selection)) {
      throw new Error('Folio navigation received an invalid source range.');
    }
    let document = await vscode.workspace.openTextDocument(uri);
    if (uri.scheme === 'folio-declaration' && document.languageId !== 'papyrus') {
      document = await vscode.languages.setTextDocumentLanguage(document, 'papyrus');
    }
    await vscode.window.showTextDocument(document, {
      preview: true,
      selection: selection === undefined ? undefined : range(selection as ProtocolRange),
    });
  };
  guarded('folio.openLocation', open);
  guarded('folio.showSource', (target) => open(target));
  const showLocations = async (
    method: 'textDocument/references' | 'textDocument/implementation',
    target: unknown, anchor: unknown, project: unknown, generation: unknown,
  ): Promise<void> => {
    const uri = navigationUri(target);
    if (!isPosition(anchor) || typeof project !== 'string' || !project
      || typeof generation !== 'number' || !Number.isSafeInteger(generation) || generation < 0) {
      throw new Error('Folio navigation requires a symbol and a valid project revision.');
    }
    const client = activeClient();
    if (!client) { throw new Error('The Folio language server is not connected.'); }
    const targets = await client.sendRequest<unknown>(method, {
      textDocument: { uri: uri.toString() }, position: anchor,
      folioProject: project, folioGeneration: generation,
      context: method === 'textDocument/references' ? { includeDeclaration: false } : undefined,
    });
    if (client !== activeClient()) { return; }
    if (!Array.isArray(targets) || !targets.every(isLocation)) {
      throw new Error('Folio navigation received invalid symbol locations.');
    }
    const locations = targets.map((location) => new vscode.Location(navigationUri(location.uri), range(location.range)));
    // showReferences is the built-in peek UI for both references and implementations.
    await vscode.commands.executeCommand('editor.action.showReferences', uri, position(anchor), locations);
  };
  guarded('folio.showReferences', showLocations.bind(undefined, 'textDocument/references'));
  guarded('folio.showImplementations', showLocations.bind(undefined, 'textDocument/implementation'));
}
