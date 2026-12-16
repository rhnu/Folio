import * as path from 'node:path';

/** A folder is a discovery boundary. A loose document may have a project anywhere above it. */
export function* ancestors(file: string, folder?: string): Generator<string> {
  for (let directory = path.dirname(file); ; directory = path.dirname(directory)) {
    yield directory;
    if ((folder && path.relative(folder, directory) === '') || path.dirname(directory) === directory) { return; }
  }
}

/** Only probe for the file. Rust owns TOML parsing, source roots and dependency selection. */
export class ManifestDiscovery {
  private readonly probes = new Map<string, Promise<boolean>>();

  constructor(private readonly exists: (file: string) => Promise<boolean>) {}

  async nearest(file: string, folder?: string): Promise<string | undefined> {
    for (const directory of ancestors(file, folder)) {
      const manifest = path.join(directory, 'folio.toml');
      let probe = this.probes.get(manifest);
      if (!probe) {
        probe = this.exists(manifest);
        this.probes.set(manifest, probe);
      }
      try {
        if (await probe) { return manifest; }
      } catch (error) {
        // Permission and transient I/O failures are not cached as missing manifests.
        if (this.probes.get(manifest) === probe) { this.probes.delete(manifest); }
        throw error;
      }
    }
    return undefined;
  }

  unwatch(directory: string): void { this.probes.delete(path.join(directory, 'folio.toml')); }

  reset(): void { this.probes.clear(); }
}
