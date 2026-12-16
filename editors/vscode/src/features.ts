import * as vscode from 'vscode';
import type { LanguageClientOptions } from 'vscode-languageclient/node';
import { ServerStatusTracker } from './serverStatus';

/** Keep didOpen and edits flowing even when a source has no owner yet. */
export function editorFeatures(
  projects: ServerStatusTracker, output: vscode.LogOutputChannel, prepareWorkspace: () => Promise<void>,
): LanguageClientOptions['middleware'] {
  const unowned = (document: vscode.TextDocument) => projects.owner(document.uri.toString()) === null;
  const deferred = (document: vscode.TextDocument) => projects.deferAutomaticFeatures(document.uri.toString());

  async function timed<T>(method: string, action: () => T | Thenable<T>): Promise<T> {
    const started = performance.now();
    try {
      return await action();
    } finally {
      output.debug(`Folio ${method}: ${(performance.now() - started).toFixed(1)} ms.`);
    }
  }

  return {
    provideWorkspaceSymbols: (query, token, next) => timed('workspace symbols', async () => {
      await prepareWorkspace();
      return token.isCancellationRequested ? [] : next(query, token);
    }),
    provideDocumentSymbols: (document, token, next) =>
      unowned(document) ? [] : timed('document symbols', () => next(document, token)),
    provideCompletionItem: (document, position, context, token, next) =>
      unowned(document) ? null : timed('completion', () => next(document, position, context, token)),
    resolveCompletionItem: (item, token, next) =>
      timed('completion resolve', () => next(item, token)),
    provideHover: (document, position, token, next) =>
      unowned(document) ? null : timed('hover', () => next(document, position, token)),
    provideSignatureHelp: (document, position, context, token, next) =>
      unowned(document) ? null : timed('signature help', () => next(document, position, context, token)),
    provideDocumentSemanticTokens: (document, token, next) =>
      deferred(document) ? null : next(document, token),
    provideCodeLenses: (document, token, next) =>
      deferred(document) ? [] : next(document, token),
    provideInlayHints: (document, range, token, next) =>
      deferred(document) ? [] : next(document, range, token),
    provideDocumentHighlights: (document, position, token, next) =>
      unowned(document) ? [] : next(document, position, token),
    provideDefinition: (document, position, token, next) =>
      unowned(document) ? null : next(document, position, token),
    provideDeclaration: (document, position, token, next) =>
      unowned(document) ? null : next(document, position, token),
    provideImplementation: (document, position, token, next) =>
      unowned(document) ? null : next(document, position, token),
    provideReferences: (document, position, options, token, next) =>
      unowned(document) ? [] : next(document, position, options, token),
    prepareRename: (document, position, token, next) =>
      unowned(document) ? null : next(document, position, token),
    provideRenameEdits: (document, position, name, token, next) =>
      unowned(document) ? null : next(document, position, name, token),
    provideDocumentFormattingEdits: (document, options, token, next) =>
      unowned(document) ? [] : next(document, options, token),
  };
}
