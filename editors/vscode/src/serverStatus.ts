import { declarationProject } from './editorOptions';

/** Project readiness is independent of the transport connection state. */
export interface ServerStatus {
  project: string;
  manifest: string;
  state: 'loading' | 'ready' | 'error';
  phase: string;
  message: string;
  completed?: number;
  total?: number;
  generation: number;
}

/** Unknown ownership allows the initial request to reach the server before its reply to didOpen. */
export class ServerStatusTracker {
  private readonly owners = new Map<string, string | null>();
  private readonly statuses = new Map<string, ServerStatus>();

  reset(): void {
    this.owners.clear();
    this.statuses.clear();
  }

  forget(uri: string): void { this.owners.delete(uri); }

  remove(project: string): void {
    this.statuses.delete(project);
    for (const [uri, id] of this.owners) {
      if (id === project) { this.owners.delete(uri); }
    }
  }

  assign(uri: string, project: string | null): void { this.owners.set(uri, project); }

  owner(uri: string): string | null | undefined {
    return declarationProject(uri) ?? this.owners.get(uri);
  }

  accept(value: unknown): value is ServerStatus {
    if (typeof value !== 'object' || value === null) { return false; }
    const update = value as ServerStatus;
    if (typeof update.project !== 'string' || !update.project
      || typeof update.manifest !== 'string' || !update.manifest.startsWith('file:')
      || !['loading', 'ready', 'error'].includes(update.state)
      || typeof update.phase !== 'string' || typeof update.message !== 'string'
      || !Number.isSafeInteger(update.generation) || update.generation < 0
      || update.generation < (this.statuses.get(update.project)?.generation ?? 0)) {
      return false;
    }
    for (const count of [update.completed, update.total]) {
      if (count !== undefined && (!Number.isSafeInteger(count) || count < 0)) { return false; }
    }
    this.statuses.set(update.project, update);
    return true;
  }

  status(uri: string): ServerStatus | undefined {
    const project = this.owner(uri);
    return project ? this.statuses.get(project) : undefined;
  }

  deferAutomaticFeatures(uri: string): boolean {
    const owner = this.owner(uri);
    return owner === null || (owner !== undefined && this.statuses.get(owner)?.state === 'loading');
  }
}

export function statusLabel(current: ServerStatus): string {
  const count = current.completed !== undefined && current.total !== undefined
    ? ` (${current.completed}/${current.total})` : '';
  if (current.state === 'loading') { return `$(sync~spin) Folio: ${current.message}${count}`; }
  return current.state === 'ready' ? '$(check) Folio' : '$(warning) Folio';
}
